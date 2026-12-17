use crate::capture::{bars_zones, zone_geometry};
use crate::colors::SourceId;
use crate::config::{BlackBarsMode, CaptureConfig, Config, Cutout, Edge};
use crate::display::PxRect;
use crate::display::layout::{Insets, PreviewGroup, bar_rects, content_rect, zone_rect};
use crate::i18n::{self, Lang};
use eframe::egui::ViewportId;

/// One sampled area, in pixels of the source monitor (its top left is the origin).
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneSpec {
    pub rect: PxRect,
    pub segments: u32,
    /// The edge of the picture it lies along; the segments follow the y axis on the left and
    /// right ones, x on the others.
    pub edge: Edge,
}

/// What belongs to the glow on the bars of a source monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct Sampling {
    /// The four edges of the picture, as `add_bars_zones` samples them.
    pub zones: Vec<ZoneSpec>,
    /// Whether the marks in the bars (the bars themselves and the cutout) are drawn. They are
    /// only while the layer is kept out of the capture: Auto would see them in the bars, and
    /// lose the bars.
    pub in_bars: bool,
    /// The bars with the glow, in pixels of the monitor; empty unless `in_bars`.
    pub bars: Vec<PxRect>,
    /// The area kept free of the glow; `None` when that is off or `!in_bars`.
    pub cutout: Option<Cutout>,
}

/// The zones are the ones `add_bars_zones` plans for `source`, placed the same way.
/// `cutout`: the normalized cutout when it is on. `in_bars`: see `Sampling::in_bars`.
pub fn bars_sampling(
    source: SourceId,
    size: (u32, u32),
    insets: Insets,
    capture: &CaptureConfig,
    cutout: Option<Cutout>,
    in_bars: bool,
) -> Sampling {
    let content = content_rect(size.0, size.1, insets);
    let zones = bars_zones(source, capture)
        .iter()
        .map(|zone| {
            let (rect, spans) = zone_geometry(size, content, zone);
            ZoneSpec {
                rect: rect.to_px(),
                segments: spans.len() as u32,
                edge: zone.edge,
            }
        })
        .collect();
    Sampling {
        zones,
        in_bars,
        bars: if in_bars {
            bar_rects(size, insets).iter().map(|b| b.rect).collect()
        } else {
            Vec::new()
        },
        cutout: cutout.filter(|_| in_bars),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreviewSpec {
    pub source: SourceId,
    pub title: String,
    /// The whole source monitor, in desktop pixels.
    pub rect: PxRect,
    pub scale: f32,
    /// The black bars the capture uses, see `source_insets`.
    pub insets: Insets,
    pub mode: BlackBarsMode,
    /// The areas sampled for the outputs.
    pub zones: Vec<ZoneSpec>,
    /// Only for a monitor with the glow on its bars.
    pub sampling: Option<Sampling>,
    /// The texts are drawn in this language; a change redraws the layer.
    pub language: Lang,
    pub hide_from_capture: bool,
}

impl PreviewSpec {
    /// `insets`: what `source_insets` says for the monitor.
    pub fn new(group: &PreviewGroup, insets: Insets, config: &Config) -> Self {
        let src = group.source.rect;
        let size = src.size_u32();
        let source = SourceId::of(group.source);
        let sampling = group.bars_glow.then(|| {
            bars_sampling(
                source,
                size,
                insets,
                &config.capture,
                config.bars_glow.active_cutout(),
                config.hide_preview_from_capture,
            )
        });
        Self {
            source,
            title: format!("SideGlow zone {:016x}", source.raw()),
            rect: src,
            scale: group.source.scale,
            insets,
            mode: config.capture.black_bars.mode,
            zones: group
                .outputs
                .iter()
                .map(|output| ZoneSpec {
                    rect: zone_rect(output, insets).translated(-src.left, -src.top),
                    segments: output.segment_count,
                    edge: output.config.source_edge,
                })
                .collect(),
            sampling,
            language: i18n::current(),
            hide_from_capture: config.hide_preview_from_capture,
        }
    }

    pub(super) fn viewport_id(&self) -> ViewportId {
        ViewportId::from_hash_of(("sideglow-zone", self.source.raw()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CaptureConfig, GlowMode};
    use crate::display::MonitorInfo;
    use crate::display::layout::resolve;
    use crate::display::test_support::{Change, center_and_right, center_to_right};

    fn capture(depth: u32, segments: u32) -> CaptureConfig {
        CaptureConfig {
            zone_depth_px: depth,
            segments,
            ..Default::default()
        }
    }

    fn zone(sampling: &Sampling, edge: Edge) -> &ZoneSpec {
        sampling.zones.iter().find(|z| z.edge == edge).unwrap()
    }

    #[test]
    fn the_edges_are_sampled_inside_the_picture() {
        let insets = Insets {
            top: 100,
            bottom: 100,
            left: 0,
            right: 0,
        };
        let s = bars_sampling(
            SourceId::test(1),
            (1920, 1080),
            insets,
            &capture(40, 6),
            None,
            true,
        );
        assert_eq!(s.zones.len(), 4);
        // The picture is y 100..980.
        assert_eq!(
            zone(&s, Edge::Top).rect,
            PxRect {
                left: 0,
                top: 100,
                right: 1920,
                bottom: 140
            }
        );
        assert_eq!(
            zone(&s, Edge::Bottom).rect,
            PxRect {
                left: 0,
                top: 940,
                right: 1920,
                bottom: 980
            }
        );
        assert_eq!(
            zone(&s, Edge::Left).rect,
            PxRect {
                left: 0,
                top: 100,
                right: 40,
                bottom: 980
            }
        );
        assert_eq!(
            zone(&s, Edge::Right).rect,
            PxRect {
                left: 1880,
                top: 100,
                right: 1920,
                bottom: 980
            }
        );
        assert!(s.zones.iter().all(|z| z.segments == 6));
    }

    #[test]
    fn a_deep_area_stays_inside_a_small_picture() {
        // The picture is y 400..680, 280 px high.
        let insets = Insets {
            top: 400,
            bottom: 400,
            left: 0,
            right: 0,
        };
        let s = bars_sampling(
            SourceId::test(1),
            (1920, 1080),
            insets,
            &capture(1000, 4),
            None,
            true,
        );
        let top = zone(&s, Edge::Top).rect;
        assert_eq!((top.top, top.bottom), (400, 680));
    }

    #[test]
    fn the_bars_are_marked_only_while_the_layer_is_hidden_from_the_capture() {
        let insets = Insets {
            top: 100,
            bottom: 100,
            left: 0,
            right: 0,
        };
        let cutout = Some(Cutout::default());
        let shown = bars_sampling(
            SourceId::test(1),
            (1920, 1080),
            insets,
            &capture(40, 4),
            cutout,
            true,
        );
        assert_eq!(shown.bars.len(), 2);
        assert_eq!(
            shown.bars[0],
            PxRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 100
            }
        );
        assert_eq!(shown.cutout, cutout);

        let hidden = bars_sampling(
            SourceId::test(1),
            (1920, 1080),
            insets,
            &capture(40, 4),
            cutout,
            false,
        );
        assert!(hidden.bars.is_empty());
        assert_eq!(hidden.cutout, None);
        // The sampled edges are inside the picture, so they stay.
        assert_eq!(hidden.zones, shown.zones);
    }

    #[test]
    fn no_bars_no_marks_but_the_edges_of_the_whole_screen() {
        let s = bars_sampling(
            SourceId::test(1),
            (1920, 1080),
            Insets::default(),
            &capture(40, 4),
            None,
            true,
        );
        assert!(s.bars.is_empty());
        assert_eq!(zone(&s, Edge::Top).rect.top, 0);
        assert_eq!(zone(&s, Edge::Right).rect.right, 1920);
    }

    // The marks in the bars (and so the cutout) are only there while the preview is hidden
    // from the capture, so that is on in the base config.
    fn base_config() -> Config {
        let mut config = center_to_right();
        config.hide_preview_from_capture = true;
        config
    }

    fn preview_of(
        config: &Config,
        monitors: &[MonitorInfo],
        insets: Insets,
        bars_glow: bool,
    ) -> PreviewSpec {
        let outputs = resolve(config, monitors);
        let group = PreviewGroup {
            source: &monitors[0],
            outputs: outputs.iter().collect(),
            bars_glow,
        };
        PreviewSpec::new(&group, insets, config)
    }

    fn preview(change: impl FnOnce(&mut Config), insets: Insets, bars_glow: bool) -> PreviewSpec {
        let mut config = base_config();
        change(&mut config);
        preview_of(&config, &center_and_right(), insets, bars_glow)
    }

    #[test]
    fn equal_config_and_insets_give_an_equal_preview() {
        let insets = Insets::symmetric(100, 0);
        for bars_glow in [false, true] {
            assert_eq!(
                preview(|_| {}, insets, bars_glow),
                preview(|_| {}, insets, bars_glow),
                "bars_glow {bars_glow}"
            );
        }
    }

    #[test]
    fn what_the_preview_shows_changes_it() {
        let changes: Vec<Change> = vec![
            ("capture.black_bars.mode", |c| {
                c.capture.black_bars.mode = BlackBarsMode::Manual;
            }),
            ("capture.segments", |c| c.capture.segments = 16),
            ("capture.zone_depth_px", |c| c.capture.zone_depth_px = 200),
            ("hide_preview_from_capture", |c| {
                c.hide_preview_from_capture = false;
            }),
            ("bars_glow.cutout_enabled", |c| {
                c.bars_glow.cutout_enabled = true;
            }),
        ];
        let base = preview(|_| {}, Insets::default(), true);
        for (name, change) in changes {
            assert_ne!(
                preview(change, Insets::default(), true),
                base,
                "{name} must change the preview"
            );
        }
        assert_ne!(
            preview(|_| {}, Insets::symmetric(100, 0), true),
            base,
            "insets must change the preview"
        );
    }

    #[test]
    fn the_cutout_changes_the_preview_only_while_it_is_on() {
        let moved = Cutout {
            x0: 20.0,
            y0: 70.0,
            x1: 80.0,
            y1: 90.0,
        };
        let on = |cutout: Cutout| {
            preview(
                move |c| {
                    c.bars_glow.cutout_enabled = true;
                    c.bars_glow.cutout = cutout;
                },
                Insets::default(),
                true,
            )
        };
        assert_ne!(on(Cutout::default()), on(moved));

        let off = |cutout: Cutout| {
            preview(
                move |c| c.bars_glow.cutout = cutout,
                Insets::default(),
                true,
            )
        };
        assert_eq!(off(Cutout::default()), off(moved));
    }

    #[test]
    fn what_the_preview_does_not_show_keeps_it() {
        let changes: Vec<Change> = vec![
            ("look.brightness", |c| c.look.brightness = 1.5),
            ("look.opacity", |c| c.look.opacity = 0.5),
            ("look.backing", |c| c.look.backing = GlowMode::Dedicated),
            ("look.fade_ms", |c| c.look.fade_ms = 300.0),
            ("bars_glow.opacity", |c| c.bars_glow.opacity = 0.5),
            ("capture.target_fps", |c| c.capture.target_fps = 60),
            ("hide_from_capture", |c| {
                c.hide_from_capture = !c.hide_from_capture;
            }),
        ];
        let insets = Insets::symmetric(100, 0);
        for bars_glow in [false, true] {
            let base = preview(|_| {}, insets, bars_glow);
            for &(name, change) in &changes {
                assert_eq!(
                    preview(change, insets, bars_glow),
                    base,
                    "{name} must not change the preview (bars_glow {bars_glow})"
                );
            }
        }
    }

    #[test]
    fn a_group_without_the_bars_glow_ignores_its_settings() {
        let base = preview(|_| {}, Insets::default(), false);
        let cutout = preview(
            |c| c.bars_glow.cutout_enabled = true,
            Insets::default(),
            false,
        );
        assert_eq!(cutout, base);
        // Without the marks in the bars, only the capture exclusion of the window follows it.
        let shown = preview(
            |c| c.hide_preview_from_capture = false,
            Insets::default(),
            false,
        );
        assert_eq!(
            PreviewSpec {
                hide_from_capture: true,
                ..shown
            },
            base
        );
    }

    #[test]
    fn hiding_the_preview_from_the_capture_changes_every_preview() {
        for bars_glow in [false, true] {
            let shown = preview(
                |c| c.hide_preview_from_capture = false,
                Insets::default(),
                bars_glow,
            );
            assert!(!shown.hide_from_capture, "bars_glow {bars_glow}");
            assert!(preview(|_| {}, Insets::default(), bars_glow).hide_from_capture);
        }
    }
}
