//! Loading and debounced saving of `%LOCALAPPDATA%\SideGlow\config.toml`.

use super::{CONFIG_VERSION, Config};
use anyhow::{Context as _, Result};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const FILE_NAME: &str = "config.toml";
const DIR_NAME: &str = "SideGlow";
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
        return path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .map_or_else(|| Some(PathBuf::from(".")), |dir| Some(dir.to_path_buf()));
    }
    std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join(DIR_NAME))
}

fn config_path() -> Option<PathBuf> {
    CONFIG_OVERRIDE
        .get()
        .cloned()
        .or_else(|| app_dir().map(|dir| dir.join(FILE_NAME)))
}

/// Versions up to 0.1.1 kept the config in the roaming profile.
fn legacy_config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join(DIR_NAME).join(FILE_NAME))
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

/// What `load_from` found.
#[derive(Debug, Default)]
struct Loaded {
    config: Config,
    notice: Option<Notice>,
    read_only: bool,
}

impl ConfigStore {
    /// Loads the config, falling back to defaults when the file is missing or broken.
    pub fn load() -> LoadedConfig {
        let path = config_path();
        if CONFIG_OVERRIDE.get().is_none()
            && let (Some(path), Some(legacy)) = (&path, legacy_config_path())
        {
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
            if self.save_failed {
                self.save_failed = false;
                self.notice = None;
            }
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
        if self.read_only {
            // Keep the file as it is; remember the state so this isn't retried.
            self.saved = config.clone();
            self.dirty_since = None;
            return;
        }
        let Some(path) = &self.path else {
            self.saved = config.clone();
            self.dirty_since = None;
            return;
        };
        match save_to(path, config) {
            Ok(()) => {
                if self.save_failed {
                    self.save_failed = false;
                    self.notice = None;
                }
                self.saved = config.clone();
                self.dirty_since = None;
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
}

/// Copies the config of an older version to the new location, once.
fn copy_legacy(path: &Path, legacy: &Path) {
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

fn load_from(path: &Path) -> Loaded {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Edge, GlowMode, MonitorId, OutputConfig};

    /// A config read from `text` as loading reads it.
    fn parse(text: &str) -> Result<Config, toml::de::Error> {
        let mut config: Config = toml::from_str(text)?;
        config.upgrade();
        Ok(config)
    }

    /// The version `text` declares.
    fn declared_version(text: &str) -> u32 {
        toml::from_str::<Config>(text).unwrap().version
    }

    /// Files written by each config version (`.gitattributes` keeps them LF), and what the
    /// current version saves after loading them: a current file comes back byte for byte.
    /// Version 1 never shipped (v0.1.0 already writes version 2), so its `glow_depth` and
    /// `falloff`, whose model was replaced by `glow_spread`, are dropped without a migration.
    const GOLDEN: [(u32, &str, &str); 3] = [
        (
            1,
            include_str!("testdata/v1.toml"),
            include_str!("testdata/v1.expected.toml"),
        ),
        (
            2,
            include_str!("testdata/v2.toml"),
            include_str!("testdata/v2.expected.toml"),
        ),
        (
            3,
            include_str!("testdata/v3.toml"),
            include_str!("testdata/v3.toml"),
        ),
    ];

    #[test]
    fn files_of_every_version_load_as_today() {
        for (declared, text, expected) in GOLDEN {
            assert_eq!(declared_version(text), declared);
            assert_eq!(
                toml::to_string_pretty(&parse(text).unwrap()).unwrap(),
                expected,
                "version {declared}"
            );
        }
    }

    #[test]
    fn migrated_files_save_unchanged() {
        for (declared, _, expected) in GOLDEN {
            let config = parse(expected).unwrap();
            assert_eq!(
                toml::to_string_pretty(&config).unwrap(),
                expected,
                "version {declared}"
            );
        }
    }

    /// An empty directory unique to the test.
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sideglow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trip() {
        let mut config = Config::default();
        config.look.brightness = 1.5;
        config.outputs.push(OutputConfig {
            source: MonitorId {
                device_path: r"\\?\DISPLAY#AAA".into(),
                device_name: r"\\.\DISPLAY1".into(),
                name: "Main".into(),
            },
            source_edge: Edge::Top,
            mode: Some(GlowMode::Dedicated),
            glow_spread: Some(0.3),
            ..Default::default()
        });
        config.outputs.push(OutputConfig {
            source_edge: Edge::Bottom,
            mode: Some(GlowMode::Overlay),
            ..Default::default()
        });
        config.look.backing = GlowMode::Dedicated;
        let text = toml::to_string_pretty(&config).unwrap();
        assert!(text.contains("glow_spread = 0.08\n"), "{text}");
        assert!(text.contains("glow_spread = 0.3\n"), "{text}");
        assert_eq!(parse(&text).unwrap(), config);
    }

    #[test]
    fn missing_fields_use_defaults() {
        let config = parse("[look]\nbrightness = 0.5\n").unwrap();
        assert_eq!(config.look.brightness, 0.5);
        assert_eq!(
            config.look.smoothing_ms,
            Config::default().look.smoothing_ms
        );
        assert_eq!(config.capture, Config::default().capture);
    }

    #[test]
    fn black_is_transparent_by_default_and_round_trips() {
        let old = parse("[look]\nbrightness = 0.5\n").unwrap();
        assert!(old.look.black_transparent);

        let mut config = Config::default();
        config.look.black_transparent = false;
        let text = toml::to_string(&config).unwrap();
        assert!(!parse(&text).unwrap().look.black_transparent, "{text}");
    }

    #[test]
    fn empty_file_is_default() {
        assert_eq!(parse("").unwrap(), Config::default());
    }

    #[test]
    fn file_without_version_counts_as_version_1() {
        assert_eq!(declared_version("[look]\nbrightness = 0.5\n"), 1);
        // So the version 1 migration applies to hand-written files too.
        let text = "[[outputs]]\nsegments = 8\nglow_spread = 0.3\n";
        let config = parse(text).unwrap();
        assert_eq!(config.outputs[0].segments, None);
        assert_eq!(config.outputs[0].glow_spread, Some(0.3));
    }

    #[test]
    fn version_2_overlay_outputs_follow_the_global_backing() {
        let text = "version = 2\n\
            [[outputs]]\nmode = \"Overlay\"\n\
            [[outputs]]\nmode = \"Dedicated\"\n";
        let config = parse(text).unwrap();
        assert_eq!(config.look.backing, GlowMode::Overlay);
        assert_eq!(config.outputs[0].mode, None);
        assert_eq!(config.outputs[1].mode, Some(GlowMode::Dedicated));
        assert_eq!(config.version, CONFIG_VERSION);
    }

    #[test]
    fn version_1_goes_through_every_migration() {
        let config = parse("[[outputs]]\nmode = \"Overlay\"\nopacity = 0.5\n").unwrap();
        assert_eq!(config.outputs[0].mode, None);
        assert_eq!(config.outputs[0].opacity, None);
    }

    #[test]
    fn explicit_overlay_in_a_current_file_is_an_override() {
        let text = format!(
            "version = {CONFIG_VERSION}\n[look]\nbacking = \"Dedicated\"\n\
            [[outputs]]\nmode = \"Overlay\"\n[[outputs]]\n"
        );
        let config = parse(&text).unwrap();
        assert_eq!(config.outputs[0].mode, Some(GlowMode::Overlay));
        assert_eq!(config.outputs[1].mode, None);
        assert_eq!(
            config.outputs[1].effective_mode(&config.look),
            GlowMode::Dedicated
        );
    }

    #[test]
    fn output_without_an_override_stays_without_one_after_saving() {
        let mut config = Config::default();
        config.outputs.push(OutputConfig::default());
        let text = toml::to_string_pretty(&config).unwrap();
        let outputs = &text[text.find("[[outputs]]").unwrap()..];
        assert!(!outputs.contains("mode"), "{outputs}");
        assert_eq!(parse(&text).unwrap().outputs[0].mode, None);
    }

    #[test]
    fn fade_on_hover_is_off_by_default_and_round_trips() {
        let old = parse("version = 3\n[look]\nbrightness = 0.5\n[[outputs]]\n").unwrap();
        assert!(!old.look.fade_on_hover);
        assert_eq!(old.look.fade_ms, 150.0);
        assert_eq!(old.outputs[0].fade_on_hover, None);
        assert!(!old.outputs[0].effective_fade(&old.look));

        let mut config = Config::default();
        config.look.fade_on_hover = true;
        config.look.fade_ms = 400.0;
        let forced_off = OutputConfig {
            fade_on_hover: Some(false),
            ..Default::default()
        };
        config.outputs = vec![OutputConfig::default(), forced_off];
        let text = toml::to_string_pretty(&config).unwrap();
        let back = parse(&text).unwrap();
        assert_eq!(back, config, "{text}");
        assert!(back.outputs[0].effective_fade(&back.look));
        assert!(!back.outputs[1].effective_fade(&back.look));
        // An output without an override does not write one.
        let first = &text[text.find("[[outputs]]").unwrap()..];
        let first = &first[..first[2..].find("[[outputs]]").unwrap()];
        assert!(!first.contains("fade_on_hover"), "{first}");
    }

    #[test]
    fn the_glow_on_bars_is_off_by_default_and_round_trips() {
        let old = parse("version = 3\n[look]\nbrightness = 0.5\n").unwrap();
        assert!(!old.bars_glow.enabled);

        let mut config = Config::default();
        config.bars_glow.enabled = true;
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(parse(&text).unwrap(), config, "{text}");
    }

    #[test]
    fn the_glow_on_bars_keeps_its_defaults_for_missing_fields() {
        // A file from PR 5 has `enabled` only: the glow must not turn invisible.
        let config = parse("version = 3\n[bars_glow]\nenabled = true\n").unwrap();
        assert!(config.bars_glow.enabled);
        assert_eq!(config.bars_glow.opacity, 1.0);
        assert!(config.bars_glow.fade_on_hover);

        for (text, expected) in [("-1.0", 0.0), ("7.0", 1.0), ("nan", 1.0)] {
            let config = parse(&format!("version = 3\n[bars_glow]\nopacity = {text}\n")).unwrap();
            assert_eq!(config.bars_glow.opacity, expected, "{text}");
        }
    }

    #[test]
    fn fade_time_is_clamped() {
        for (text, expected) in [
            ("fade_ms = -5.0", 0.0),
            ("fade_ms = 99999.0", 1000.0),
            ("fade_ms = nan", 150.0),
        ] {
            let config = parse(&format!("version = 3\n[look]\n{text}\n")).unwrap();
            assert_eq!(config.look.fade_ms, expected, "{text}");
        }
    }

    #[test]
    fn ui_names_are_accepted_for_the_backing() {
        let text = format!(
            "version = {CONFIG_VERSION}\n[look]\nbacking = \"Black\"\n\
            [[outputs]]\nmode = \"Transparent\"\n"
        );
        let config = parse(&text).unwrap();
        assert_eq!(config.look.backing, GlowMode::Dedicated);
        assert_eq!(config.outputs[0].mode, Some(GlowMode::Overlay));
    }

    #[test]
    fn missing_file_loads_defaults_silently() {
        let dir = temp_dir("missing");
        let loaded = load_from(&dir.join(FILE_NAME));
        assert_eq!(loaded.config, Config::default());
        assert!(loaded.notice.is_none() && !loaded.read_only);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn language_is_optional_and_a_bad_value_keeps_the_rest() {
        use crate::i18n::Language;
        // Files from before the setting, and the current version, with and without it.
        assert_eq!(parse("version = 3\n").unwrap().language, Language::Auto);
        assert_eq!(parse("language = \"ru\"\n").unwrap().language, Language::Ru);
        // An unknown value is not an error that would reset the file.
        let config = parse("language = \"tlh\"\n[look]\nbrightness = 0.5\n").unwrap();
        assert_eq!(config.language, Language::Auto);
        assert_eq!(config.look.brightness, 0.5);
        // It is saved and read back.
        let config = Config {
            language: Language::Ru,
            ..Config::default()
        };
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(parse(&text).unwrap().language, Language::Ru);
        assert_eq!(config.version, CONFIG_VERSION);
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
