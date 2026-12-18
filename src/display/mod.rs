//! Physical monitor geometry and the mapping of capture zones onto neighbouring monitors.

pub mod layout;
mod names;
#[cfg(test)]
pub(crate) mod test_support;
mod watch;

pub use names::disambiguate_names;
pub use watch::MonitorWatcher;

use crate::config::MonitorId;

/// Rectangle in physical pixels of the virtual desktop. `right`/`bottom` are exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    #[cfg(test)]
    pub const fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    /// The x and the y range, each `(start, end)`, as `Edge::along` and `Edge::across` take
    /// them.
    pub const fn ranges(&self) -> ((i32, i32), (i32, i32)) {
        ((self.left, self.right), (self.top, self.bottom))
    }

    /// The same rectangle moved by `dx` and `dy` pixels.
    pub const fn translated(self, dx: i32, dy: i32) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right + dx,
            bottom: self.bottom + dy,
        }
    }

    /// The smallest rectangle holding both.
    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// The size in pixels; an inverted rectangle has none.
    pub fn size_u32(&self) -> (u32, u32) {
        (self.width().max(0) as u32, self.height().max(0) as u32)
    }
}

/// Raw `HMONITOR`. Only valid until the display configuration changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MonitorHandle(pub isize);

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    pub id: MonitorId,
    /// The monitor's handle, as Windows gave it.
    pub handle: MonitorHandle,
    pub rect: PxRect,
    /// DPI scale factor (1.0 = 96 DPI).
    pub scale: f32,
    pub is_primary: bool,
}

impl MonitorInfo {
    /// What tells connected monitors apart: the handle and the device path. The handle alone
    /// is not enough, as Windows reuses handle values when the display configuration changes.
    /// Capture sessions and `SourceId` are keyed by it. A saved `MonitorId` is matched to a
    /// monitor with `MonitorId::matches` instead.
    pub fn identity(&self) -> (MonitorHandle, &str) {
        (self.handle, &self.id.device_path)
    }

    /// Whether `other` is this monitor, by `identity`.
    pub fn is_same_monitor(&self, other: &Self) -> bool {
        self.identity() == other.identity()
    }
}

/// The primary monitor, else the first one.
pub fn primary_or_first(monitors: &[MonitorInfo]) -> Option<&MonitorInfo> {
    monitors.iter().find(|m| m.is_primary).or(monitors.first())
}

#[cfg(test)]
mod tests {
    use super::test_support::monitor;
    use super::*;

    #[test]
    fn a_monitor_is_its_handle_and_device_path() {
        let a = monitor("A", PxRect::new(0, 0, 1920, 1080), true);
        let moved = MonitorInfo {
            rect: PxRect::new(1920, 0, 1920, 1080),
            is_primary: false,
            ..a.clone()
        };
        assert!(a.is_same_monitor(&moved));

        // Windows reuses handle values after a display change.
        let mut reused = a.clone();
        reused.id.device_path = "path-B".into();
        assert!(!a.is_same_monitor(&reused));
        let mut other_handle = a.clone();
        other_handle.handle = MonitorHandle(a.handle.0 + 1);
        assert!(!a.is_same_monitor(&other_handle));
    }

    #[test]
    fn a_union_holds_both_rectangles() {
        let left = PxRect::new(-1920, 200, 1920, 1080);
        let primary = PxRect::new(0, 0, 2560, 1440);
        let both = PxRect {
            left: -1920,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        assert_eq!(left.union(primary), both);
        assert_eq!(primary.union(left), both);
    }
}
