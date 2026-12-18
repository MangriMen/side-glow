//! Versions of the config file and the migrations between them.

use super::{Config, GlowMode};

pub const CONFIG_VERSION: u32 = 3;

pub(super) fn legacy_version() -> u32 {
    1
}

impl Config {
    /// Brings a config read from a file up to date: the migrations from the version the file
    /// declares, then clamping into range. A file from a newer version is not migrated, only
    /// marked as this version and clamped; the store keeps that file read-only.
    pub fn upgrade(&mut self) {
        self.migrate();
        self.sanitize();
    }

    /// Moves what older versions stored into today's fields, in version order, and marks the
    /// config as the current version.
    fn migrate(&mut self) {
        if self.version < 2 {
            // Version 1 stored these on every output. Since version 2 they are global
            // settings, and a value on an output is an override.
            for output in &mut self.outputs {
                output.segments = None;
                output.zone_depth_px = None;
                output.opacity = None;
            }
        }
        if self.version < 3 {
            // Version 3 has a global backing; a mode on an output is an override. Every
            // output of an older file had one, and Overlay is the global default, so those
            // are not overrides.
            for output in &mut self.outputs {
                if output.mode == Some(GlowMode::Overlay) {
                    output.mode = None;
                }
            }
        }
        self.version = CONFIG_VERSION;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OutputConfig;
    use crate::config::parse;

    #[test]
    fn version_1_output_values_become_global() {
        let mut config = Config {
            version: 1,
            ..Default::default()
        };
        config.outputs.push(OutputConfig {
            segments: Some(8),
            zone_depth_px: Some(120),
            opacity: Some(1.0),
            glow_spread: Some(0.3),
            ..Default::default()
        });
        config.migrate();
        assert_eq!(config.version, CONFIG_VERSION);
        let output = &config.outputs[0];
        assert_eq!(
            (output.segments, output.zone_depth_px, output.opacity),
            (None, None, None)
        );
        // Overrides that already existed in version 1 are kept.
        assert_eq!(output.glow_spread, Some(0.3));
    }

    #[test]
    fn a_newer_file_is_not_migrated() {
        let mut config = Config {
            version: CONFIG_VERSION + 1,
            ..Default::default()
        };
        config.outputs.push(OutputConfig {
            mode: Some(GlowMode::Overlay),
            segments: Some(8),
            ..Default::default()
        });
        config.migrate();
        assert_eq!(config.version, CONFIG_VERSION);
        let output = &config.outputs[0];
        assert_eq!(
            (output.mode, output.segments),
            (Some(GlowMode::Overlay), Some(8))
        );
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
}
