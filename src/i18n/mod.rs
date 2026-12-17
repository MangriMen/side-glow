//! Interface text in the language the user picked (or the one of Windows).
//!
//! The strings live in `en.toml` (the base) and `ru.toml`, keyed by name; `Key` lists the
//! names once, so the code can't ask for one that doesn't exist. A test checks that both
//! files hold exactly the keys of `Key` with the same `{placeholders}`. A string missing from
//! the chosen language falls back to English. Logs are not translated.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

const EN: &str = include_str!("en.toml");
const RU: &str = include_str!("ru.toml");

macro_rules! keys {
    ($($variant:ident => $name:literal,)*) => {
        /// One interface string. The order matters: a key indexes its table.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Key { $($variant,)* }

        impl Key {
            pub const ALL: &'static [Key] = &[$(Key::$variant,)*];

            /// The name used in the `.toml` files.
            pub const fn name(self) -> &'static str {
                match self { $(Key::$variant => $name,)* }
            }
        }
    };
}

keys! {
    WindowTitle => "window_title",
    TraySettings => "tray_settings",
    TrayPause => "tray_pause",
    TrayQuit => "tray_quit",
    TrayOpenConfig => "tray_open_config",
    TrayOpenLog => "tray_open_log",
    TrayTooltipPaused => "tray_tooltip_paused",
    ErrorStart => "error_start",
    ErrorCrash => "error_crash",
    ErrorAlreadyRunning => "error_already_running",
    LogHint => "log_hint",
    NoticeReadFailed => "notice_read_failed",
    NoticeNewerVersion => "notice_newer_version",
    NoticeInvalidMoved => "notice_invalid_moved",
    NoticeInvalidStuck => "notice_invalid_stuck",
    NoticeSaveFailed => "notice_save_failed",
    Language => "language",
    LanguageAuto => "language_auto",
    HelpLanguage => "help_language",
    On => "on",
    Off => "off",
    Auto => "auto",
    Manual => "manual",
    Cancel => "cancel",
    UnitMs => "unit_ms",
    UnitPx => "unit_px",
    SideTop => "side_top",
    SideBottom => "side_bottom",
    SideLeft => "side_left",
    SideRight => "side_right",
    EdgeTop => "edge_top",
    EdgeBottom => "edge_bottom",
    EdgeLeft => "edge_left",
    EdgeRight => "edge_right",
    BackingTransparent => "backing_transparent",
    BackingBlack => "backing_black",
    MappingStretch => "mapping_stretch",
    MappingAligned => "mapping_aligned",
    UseGlobal => "use_global",
    GlobalValue => "global_value",
    SectionMonitors => "section_monitors",
    SectionLook => "section_look",
    SectionCapture => "section_capture",
    SectionBlackBars => "section_black_bars",
    SectionOutputs => "section_outputs",
    AutoLayout => "auto_layout",
    ShowZonePreview => "show_zone_preview",
    HideFromCapture => "hide_from_capture",
    HidePreviewFromCapture => "hide_preview_from_capture",
    Autostart => "autostart",
    Pause => "pause",
    Resume => "resume",
    Reset => "reset",
    ResetConfirm => "reset_confirm",
    Quit => "quit",
    StatusPaused => "status_paused",
    StatusNothing => "status_nothing",
    StatusRunning => "status_running",
    StatusStarting => "status_starting",
    StatusError => "status_error",
    Backing => "backing",
    Brightness => "brightness",
    Saturation => "saturation",
    Opacity => "opacity",
    BlackTransparent => "black_transparent",
    GlowSpread => "glow_spread",
    Smoothing => "smoothing",
    FadeOnHover => "fade_on_hover",
    FadeTime => "fade_time",
    Segments => "segments",
    SamplingDepth => "sampling_depth",
    CaptureFps => "capture_fps",
    SampleStride => "sample_stride",
    UseAsManual => "use_as_manual",
    BarsThreshold => "bars_threshold",
    BarsMinSize => "bars_min_size",
    GlowOnBars => "glow_on_bars",
    BarsOffWarning => "bars_off_warning",
    BarsGlowOpacity => "bars_glow_opacity",
    BarsGlowFade => "bars_glow_fade",
    Cutout => "cutout",
    CutoutHint => "cutout_hint",
    NoOutputs => "no_outputs",
    OutputTitle => "output_title",
    Disconnected => "disconnected",
    Duplicate => "duplicate",
    Remove => "remove",
    Forget => "forget",
    AddOutput => "add_output",
    DetectLayout => "detect_layout",
    CaptureFrom => "capture_from",
    Edge => "edge",
    GlowOn => "glow_on",
    Mapping => "mapping",
    Overrides => "overrides",
    MapNoMonitors => "map_no_monitors",
    BarsStatusSides => "bars_status_sides",
    BarsStatusSet => "bars_status_set",
    BarsStatusFound => "bars_status_found",
    BarsStatusWaiting => "bars_status_waiting",
    BarsStatusNone => "bars_status_none",
    PreviewKeptFree => "preview_kept_free",
    LegendZone => "legend_zone",
    LegendSampling => "legend_sampling",
    LegendHiddenMarks => "legend_hidden_marks",
    LegendHatched => "legend_hatched",
    LegendCutout => "legend_cutout",
    LegendPicture => "legend_picture",
    SummaryOff => "summary_off",
    SummaryNone => "summary_none",
    SummaryBars => "summary_bars",
    HelpAutoLayout => "help_auto_layout",
    HelpZonePreview => "help_zone_preview",
    HelpHideFromCapture => "help_hide_from_capture",
    HelpHidePreviewFromCapture => "help_hide_preview_from_capture",
    HelpBlackBars => "help_black_bars",
    HelpBarsThreshold => "help_bars_threshold",
    HelpBarsMinSize => "help_bars_min_size",
    HelpBarsUseAsManual => "help_bars_use_as_manual",
    HelpBarsGlow => "help_bars_glow",
    HelpBarsGlowOpacity => "help_bars_glow_opacity",
    HelpBarsGlowFade => "help_bars_glow_fade",
    HelpBarsGlowCutout => "help_bars_glow_cutout",
    HelpBarsManual => "help_bars_manual",
    HelpMapAuto => "help_map_auto",
    HelpMapManual => "help_map_manual",
    HelpBrightness => "help_brightness",
    HelpSaturation => "help_saturation",
    HelpOpacity => "help_opacity",
    HelpBlackTransparent => "help_black_transparent",
    HelpGlowSpread => "help_glow_spread",
    HelpSmoothing => "help_smoothing",
    HelpZones => "help_zones",
    HelpZoneDepth => "help_zone_depth",
    HelpFps => "help_fps",
    HelpStride => "help_stride",
    HelpOutputEnabled => "help_output_enabled",
    HelpMode => "help_mode",
    HelpBacking => "help_backing",
    HelpFadeOnHover => "help_fade_on_hover",
    HelpFadeMs => "help_fade_ms",
    HelpFadeOutput => "help_fade_output",
    HelpMapping => "help_mapping",
    HelpOverrides => "help_overrides",
    HelpSource => "help_source",
    HelpEdge => "help_edge",
    HelpTarget => "help_target",
    HelpAdd => "help_add",
    HelpAddNone => "help_add_none",
    HelpRemove => "help_remove",
    HelpForget => "help_forget",
    HelpDetect => "help_detect",
    HelpPause => "help_pause",
    HelpAutostart => "help_autostart",
    HelpReset => "help_reset",
    HelpQuit => "help_quit",
}

/// The choice stored in the config file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    En,
    Ru,
    /// The display language of Windows.
    // An unknown value (a typo, a language of a newer build) must not make the whole file
    // invalid, which would reset every setting. `other` has to be on the last variant.
    #[default]
    #[serde(other)]
    Auto,
}

impl Language {
    /// In the order of the selector.
    pub const ALL: [Self; 3] = [Self::Auto, Self::En, Self::Ru];

    /// What the language is called in the selector: its own name, so it can be found
    /// while the interface is in another one.
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => tr(Key::LanguageAuto),
            Self::En => "English",
            Self::Ru => "Русский",
        }
    }

    pub fn resolve(self) -> Lang {
        match self {
            Self::Auto => system_language(),
            Self::En => Lang::En,
            Self::Ru => Lang::Ru,
        }
    }
}

/// A language the texts exist in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Lang {
    En = 1,
    Ru = 2,
}

/// 0: not chosen yet, then the language of Windows is used.
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Parses the texts and picks the language of Windows. Called first thing, so the panic hook
/// and an early error dialog never do that themselves, and read no config.
pub fn init() {
    set(Language::Auto);
    tables();
}

/// Switches the interface language; takes effect for the next `tr` call.
pub fn set(language: Language) {
    CURRENT.store(language.resolve() as u8, Ordering::Relaxed);
}

pub fn current() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Ru,
        _ => {
            let lang = system_language();
            CURRENT.store(lang as u8, Ordering::Relaxed);
            lang
        }
    }
}

type Table = Vec<Option<&'static str>>;

fn tables() -> &'static [Table; 2] {
    static TABLES: OnceLock<[Table; 2]> = OnceLock::new();
    TABLES.get_or_init(|| [load(EN, "en"), load(RU, "ru")])
}

/// Never panics (it may run in the panic hook): a broken file gives an empty table, and the
/// key name is shown instead. Tests make sure that does not happen.
fn load(source: &str, name: &str) -> Table {
    let mut strings = match parse(source) {
        Ok(strings) => strings,
        Err(err) => {
            log::error!("cannot parse the {name} texts: {err}");
            HashMap::new()
        }
    };
    Key::ALL
        .iter()
        .map(|key| {
            strings
                .remove(key.name())
                .map(|text| &*Box::leak(text.into_boxed_str()))
        })
        .collect()
}

fn parse(source: &str) -> Result<HashMap<String, String>, toml::de::Error> {
    toml::from_str(source)
}

/// The text of `key` in the current language.
pub fn tr(key: Key) -> &'static str {
    let [en, ru] = tables();
    let index = key as usize;
    if current() == Lang::Ru
        && let Some(text) = ru[index]
    {
        return text;
    }
    en[index].unwrap_or_else(|| key.name())
}

/// `tr` with `{name}` replaced by the given values.
pub fn tr_args(key: Key, args: &[(&str, &dyn Display)]) -> String {
    let template = tr(key);
    // A renamed placeholder or a forgotten argument would show up as a literal `{name}`.
    debug_assert!(
        args.iter()
            .all(|(name, _)| pieces(template).any(|piece| piece == Piece::Name(name))),
        "{} does not use all of its arguments",
        key.name()
    );
    fill(template, args)
}

/// Replaces `{name}` in `template` in one pass, so a value is never expanded again.
/// A name that isn't given stays as it is.
fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    for piece in pieces(template) {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Name(name) => {
                if let Some((_, value)) = args.iter().find(|(n, _)| *n == name) {
                    out.push_str(&value.to_string());
                } else {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
        }
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
enum Piece<'a> {
    Text(&'a str),
    Name(&'a str),
}

/// `template` as text and `{name}` placeholders. `{{` and `}}` are a literal brace, as in
/// `format!`; any other brace that doesn't open a placeholder is kept as text.
fn pieces(template: &str) -> impl Iterator<Item = Piece<'_>> {
    let mut rest = template;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (piece, len) = if let Some(name) = placeholder_at(rest) {
            (Piece::Name(name), name.len() + 2)
        } else if rest.starts_with("{{") || rest.starts_with("}}") {
            (Piece::Text(&rest[..1]), 2)
        } else {
            // Up to the next brace; a brace that starts `rest` is a lone one (ASCII, 1 byte).
            let len = match rest.find(['{', '}']) {
                Some(0) => 1,
                Some(at) => at,
                None => rest.len(),
            };
            (Piece::Text(&rest[..len]), len)
        };
        rest = &rest[len..];
        Some(piece)
    })
}

/// `{name}` at the start of `text` (name: lowercase letters and `_`), the name only.
fn placeholder_at(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('{')?;
    let end = inner.find('}')?;
    let name = &inner[..end];
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')).then_some(name)
}

/// The language for a Windows language tag such as `ru-RU`; anything else is English.
pub fn lang_from_tag(tag: &str) -> Lang {
    let primary = tag.split(['-', '_']).next().unwrap_or("");
    if primary.eq_ignore_ascii_case("ru") {
        Lang::Ru
    } else {
        Lang::En
    }
}

fn system_language() -> Lang {
    system_tag().map_or(Lang::En, |tag| lang_from_tag(&tag))
}

/// The first of the user's preferred display languages, e.g. `ru-RU`.
#[cfg(windows)]
fn system_tag() -> Option<String> {
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    use windows::core::PWSTR;

    let mut count = 0u32;
    let mut len = 0u32;
    // SAFETY: the first call only asks for the buffer size; the second one gets a buffer of
    // exactly that many UTF-16 units. All pointers live for the call.
    unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &raw mut count, None, &raw mut len).ok()?;
        if len == 0 {
            return None;
        }
        let mut buffer = vec![0u16; len as usize];
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &raw mut count,
            Some(PWSTR(buffer.as_mut_ptr())),
            &raw mut len,
        )
        .ok()?;
        // A list of NUL-terminated names; the first one is the preferred.
        let end = buffer.iter().position(|&unit| unit == 0)?;
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
}

#[cfg(not(windows))]
fn system_tag() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn names() -> BTreeSet<&'static str> {
        Key::ALL.iter().map(|key| key.name()).collect()
    }

    fn placeholders(text: &str) -> BTreeSet<&str> {
        pieces(text)
            .filter_map(|piece| match piece {
                Piece::Name(name) => Some(name),
                Piece::Text(_) => None,
            })
            .collect()
    }

    #[test]
    fn key_names_are_unique_and_indexed_in_order() {
        assert_eq!(names().len(), Key::ALL.len());
        for (index, key) in Key::ALL.iter().enumerate() {
            assert_eq!(*key as usize, index, "{} is out of order", key.name());
        }
    }

    #[test]
    fn every_language_has_exactly_the_keys() {
        for (language, source) in [("en", EN), ("ru", RU)] {
            let strings = parse(source).unwrap_or_else(|err| panic!("{language}.toml: {err}"));
            let have: BTreeSet<&str> = strings.keys().map(String::as_str).collect();
            let missing: Vec<_> = names().difference(&have).copied().collect();
            let extra: Vec<_> = have.difference(&names()).copied().collect();
            assert!(missing.is_empty(), "{language}.toml lacks {missing:?}");
            assert!(extra.is_empty(), "{language}.toml has unused {extra:?}");
            for (key, text) in &strings {
                assert!(!text.trim().is_empty(), "{language}.toml: {key} is empty");
            }
        }
    }

    #[test]
    fn languages_use_the_same_placeholders() {
        let en = parse(EN).unwrap();
        let ru = parse(RU).unwrap();
        for key in Key::ALL {
            let name = key.name();
            assert_eq!(
                placeholders(&en[name]),
                placeholders(&ru[name]),
                "placeholders of {name} differ"
            );
        }
    }

    #[test]
    fn placeholders_are_replaced_in_one_pass() {
        let en = parse(EN).unwrap();
        let template = &en[Key::NoticeNewerVersion.name()];
        assert!(template.contains("{version}"));
        // A value that looks like a placeholder is not replaced again.
        let text = tr_args(Key::NoticeReadFailed, &[("error", &"{error}")]);
        assert!(text.contains("{error}"));
        // A name that isn't given stays as written.
        assert!(tr_args(Key::NoticeNewerVersion, &[]).contains("{version}"));
    }

    #[test]
    fn fill_replaces_only_given_names_and_keeps_other_braces() {
        let args: &[(&str, &dyn Display)] = &[("a", &1), ("b", &"x"), ("name", &"сбой")];
        for (template, expected) in [
            ("{a} and {a}", "1 and 1"),
            ("{a} {unknown} {b}", "1 {unknown} x"),
            ("Ошибка: {name}!", "Ошибка: сбой!"),
            // Only lowercase ASCII and `_` make a name; a brace that opens none stays.
            ("a {", "a {"),
            ("a {name", "a {name"),
            ("a }", "a }"),
            ("{}", "{}"),
            ("{Name}", "{Name}"),
            ("{a b}", "{a b}"),
            ("{a1}", "{a1}"),
            ("{a{b}", "{ax"),
            ("Ошибка {", "Ошибка {"),
            // Doubled braces are a literal brace, as in `format!`.
            ("{{a}}", "{a}"),
            ("{{{a}}}", "{1}"),
            ("{{}} и {{", "{} и {"),
        ] {
            assert_eq!(fill(template, args), expected, "{template}");
        }
    }

    #[test]
    fn an_escaped_name_is_not_a_placeholder() {
        assert_eq!(placeholders("{{a}} {b}"), BTreeSet::from(["b"]));
    }

    #[test]
    fn language_is_found_by_tag() {
        assert_eq!(lang_from_tag("ru-RU"), Lang::Ru);
        assert_eq!(lang_from_tag("ru"), Lang::Ru);
        assert_eq!(lang_from_tag("RU_ru"), Lang::Ru);
        assert_eq!(lang_from_tag("en-US"), Lang::En);
        assert_eq!(lang_from_tag("de-DE"), Lang::En);
        assert_eq!(lang_from_tag("rue"), Lang::En);
        assert_eq!(lang_from_tag(""), Lang::En);
    }

    #[test]
    fn unknown_language_in_the_file_means_auto() {
        #[derive(Deserialize)]
        struct File {
            language: Language,
        }
        let parse = |text: &str| toml::from_str::<File>(text).unwrap().language;
        assert_eq!(parse("language = \"ru\""), Language::Ru);
        assert_eq!(parse("language = \"en\""), Language::En);
        assert_eq!(parse("language = \"auto\""), Language::Auto);
        assert_eq!(parse("language = \"klingon\""), Language::Auto);
    }

    #[test]
    fn language_round_trips_through_toml() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct File {
            language: Language,
        }
        for language in Language::ALL {
            let text = toml::to_string(&File { language }).unwrap();
            assert_eq!(toml::from_str::<File>(&text).unwrap().language, language);
        }
    }
}
