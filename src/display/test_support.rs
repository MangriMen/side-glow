//! Fixtures shared by the tests of several modules.

use super::layout::FrameRect;
use super::{MonitorHandle, MonitorInfo, PxRect};
use crate::config::{Config, Edge, MonitorId, OutputConfig};

/// A rectangle inside a frame from its left, top, right and bottom.
pub fn frame(left: u32, top: u32, right: u32, bottom: u32) -> FrameRect {
    FrameRect {
        left,
        top,
        right,
        bottom,
    }
}

pub fn monitor(name: &str, rect: PxRect, primary: bool) -> MonitorInfo {
    MonitorInfo {
        id: MonitorId {
            device_path: format!("path-{name}"),
            device_name: format!(r"\\.\{name}"),
            name: name.into(),
        },
        handle: MonitorHandle(rect.left as isize * 7 + rect.top as isize + 1),
        rect,
        scale: 1.0,
        is_primary: primary,
    }
}

/// A primary monitor and a shorter one on its right, starting 360 px lower, so the mapping
/// changes the segments.
pub fn center_and_right() -> [MonitorInfo; 2] {
    [
        monitor("C", PxRect::new(0, 0, 2560, 1440), true),
        monitor("R", PxRect::new(2560, 360, 1920, 720), false),
    ]
}

/// One output from the center monitor to the right one, everything else at the defaults.
pub fn center_to_right() -> Config {
    let [c, r] = center_and_right();
    Config {
        outputs: vec![OutputConfig {
            source: c.id,
            target: r.id,
            source_edge: Edge::Right,
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// One named change of the config, for the tables of the spec tests.
pub type Change = (&'static str, fn(&mut Config));
