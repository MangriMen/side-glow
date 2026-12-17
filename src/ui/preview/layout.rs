//! What the zone preview marks, worked out from its spec in pixels of the monitor; no drawing.

use super::spec::{PreviewSpec, ZoneSpec};
use crate::config::{BlackBarsMode, Edge};
use crate::display::PxRect;
use crate::display::layout::{FrameRect, Insets, bar_rects, content_rect};
use crate::i18n::{Key, tr, tr_args};

/// Bars thinner than this (in pixels) get no label: it wouldn't fit.
const MIN_LABELED_BAR: u32 = 14;

/// The picture and the bars around it, in pixels of the monitor (its top left is the origin).
#[derive(Debug, PartialEq)]
pub(super) struct PictureLayout {
    /// The picture without the bars.
    pub picture: PxRect,
    /// Whether anything is cut off around the picture.
    pub has_bars: bool,
    /// The bars thick enough for a label, each with its thickness in pixels.
    pub labeled_bars: Vec<(PxRect, u32)>,
    /// The bars as the capture clamps them.
    pub used: Insets,
}

impl PictureLayout {
    pub fn of(spec: &PreviewSpec) -> Self {
        let size = spec.rect.size_u32();
        let content = content_rect(size.0, size.1, spec.insets);
        let labeled_bars = bar_rects(size, spec.insets)
            .into_iter()
            .map(|bar| {
                let thickness = bar
                    .edge
                    .across((bar.rect.width(), bar.rect.height()))
                    .unsigned_abs();
                (bar.rect, thickness)
            })
            .filter(|&(_, thickness)| thickness >= MIN_LABELED_BAR)
            .collect();
        Self {
            picture: content.to_px(),
            has_bars: content != FrameRect::whole(size.0, size.1),
            labeled_bars,
            used: Insets {
                top: content.top,
                bottom: size.1 - content.bottom,
                left: content.left,
                right: size.0 - content.right,
            },
        }
    }
}

/// The thickness of an area across its edge.
pub(super) fn depth(zone: &ZoneSpec) -> i32 {
    zone.edge.across((zone.rect.width(), zone.rect.height()))
}

/// Where an output samples the same edge, its own label is enough.
pub(super) fn sampled_edge_needs_label(spec: &PreviewSpec, edge: Edge) -> bool {
    !spec.zones.iter().any(|z| z.edge == edge)
}

/// A row of the legend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Zone,
    Sampling,
    HiddenMarks,
    Hatched,
    Cutout,
    Picture,
}

impl Mark {
    pub fn label(self) -> &'static str {
        tr(match self {
            Self::Zone => Key::LegendZone,
            Self::Sampling => Key::LegendSampling,
            Self::HiddenMarks => Key::LegendHiddenMarks,
            Self::Hatched => Key::LegendHatched,
            Self::Cutout => Key::LegendCutout,
            Self::Picture => Key::LegendPicture,
        })
    }
}

/// What the colors mean, for the ones in use.
pub(super) fn legend_rows(spec: &PreviewSpec, has_bars: bool) -> Vec<Mark> {
    let mut rows = Vec::new();
    if !spec.zones.is_empty() {
        rows.push(Mark::Zone);
    }
    if let Some(sampling) = &spec.sampling {
        rows.push(Mark::Sampling);
        if !sampling.in_bars {
            rows.push(Mark::HiddenMarks);
        } else if !sampling.bars.is_empty() {
            rows.push(Mark::Hatched);
        }
        if sampling.cutout.is_some() {
            rows.push(Mark::Cutout);
        }
    }
    if has_bars {
        rows.push(Mark::Picture);
    }
    rows
}

/// What the capture does about black bars, for the middle of the picture.
pub(super) fn summary(mode: BlackBarsMode, insets: Insets, has_bars: bool) -> String {
    let name = match mode {
        BlackBarsMode::Off => return tr(Key::SummaryOff).to_owned(),
        BlackBarsMode::Auto => tr(Key::Auto).to_lowercase(),
        BlackBarsMode::Manual => tr(Key::Manual).to_lowercase(),
    };
    if !has_bars {
        return tr_args(Key::SummaryNone, &[("mode", &name)]);
    }
    tr_args(
        Key::SummaryBars,
        &[
            ("mode", &name),
            ("top", &insets.top),
            ("bottom", &insets.bottom),
            ("left", &insets.left),
            ("right", &insets.right),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::SourceId;
    use crate::config::{CaptureConfig, Cutout};
    use crate::display::layout::max_inset;
    use crate::i18n::Lang;
    use crate::ui::preview::spec::{Sampling, bars_sampling};

    fn spec(insets: Insets) -> PreviewSpec {
        PreviewSpec {
            source: SourceId::test(1),
            title: String::new(),
            rect: PxRect::new(0, 0, 1920, 1080),
            scale: 1.0,
            insets,
            mode: BlackBarsMode::Off,
            zones: Vec::new(),
            sampling: None,
            language: Lang::En,
            hide_from_capture: true,
        }
    }

    fn sampling(in_bars: bool) -> Sampling {
        let capture = CaptureConfig {
            zone_depth_px: 40,
            segments: 4,
            ..Default::default()
        };
        bars_sampling(
            SourceId::test(1),
            (1920, 1080),
            Insets::symmetric(100, 0),
            &capture,
            Some(Cutout::default()),
            in_bars,
        )
    }

    #[test]
    fn the_legend_names_only_what_is_drawn() {
        let mut spec = spec(Insets::default());
        assert_eq!(legend_rows(&spec, false), []);
        spec.sampling = Some(sampling(true));
        assert_eq!(
            legend_rows(&spec, true),
            [Mark::Sampling, Mark::Hatched, Mark::Cutout, Mark::Picture]
        );
        // Without the hiding, the marks are not drawn and the legend says why.
        spec.sampling = Some(sampling(false));
        assert_eq!(
            legend_rows(&spec, true),
            [Mark::Sampling, Mark::HiddenMarks, Mark::Picture]
        );
        spec.zones.push(ZoneSpec {
            rect: PxRect::new(0, 0, 40, 1080),
            segments: 4,
            edge: Edge::Left,
        });
        assert_eq!(legend_rows(&spec, true).first(), Some(&Mark::Zone));
    }

    #[test]
    fn a_full_picture_has_no_bars() {
        let layout = PictureLayout::of(&spec(Insets::default()));
        assert_eq!(layout.picture, PxRect::new(0, 0, 1920, 1080));
        assert!(!layout.has_bars);
        assert!(layout.labeled_bars.is_empty());
        assert_eq!(layout.used, Insets::default());
    }

    #[test]
    fn only_bars_thick_enough_are_labeled() {
        let insets = Insets {
            top: 100,
            bottom: 100,
            left: 10,
            right: 0,
        };
        let layout = PictureLayout::of(&spec(insets));
        // The left bar is 10 px thick, too thin for a label.
        assert_eq!(
            layout.labeled_bars,
            [
                (
                    PxRect {
                        left: 0,
                        top: 0,
                        right: 1920,
                        bottom: 100
                    },
                    100
                ),
                (
                    PxRect {
                        left: 0,
                        top: 980,
                        right: 1920,
                        bottom: 1080
                    },
                    100
                ),
            ]
        );
        assert_eq!(layout.used, insets);
        assert!(layout.has_bars);
        assert_eq!(
            layout.picture,
            PxRect {
                left: 10,
                top: 100,
                right: 1920,
                bottom: 980
            }
        );
    }

    #[test]
    fn the_bars_are_clamped_as_the_capture_does() {
        let insets = Insets {
            top: 2000,
            bottom: 0,
            left: 0,
            right: 0,
        };
        let layout = PictureLayout::of(&spec(insets));
        assert_eq!(layout.used.top, max_inset(1080));
        assert_eq!(layout.picture.top, 432);
    }

    #[test]
    fn sampled_edge_needs_label_only_without_an_output_on_it() {
        let mut spec = spec(Insets::default());
        spec.zones.push(ZoneSpec {
            rect: PxRect::new(0, 0, 40, 1080),
            segments: 4,
            edge: Edge::Left,
        });
        assert!(!sampled_edge_needs_label(&spec, Edge::Left));
        assert!(sampled_edge_needs_label(&spec, Edge::Top));
    }

    #[test]
    fn summary_says_off_and_the_bar_sizes() {
        assert_eq!(
            summary(BlackBarsMode::Off, Insets::default(), false),
            tr(Key::SummaryOff)
        );
        let insets = Insets {
            top: 100,
            bottom: 90,
            left: 0,
            right: 0,
        };
        let text = summary(BlackBarsMode::Manual, insets, true);
        assert!(text.contains("100") && text.contains("90"), "{text}");
    }
}
