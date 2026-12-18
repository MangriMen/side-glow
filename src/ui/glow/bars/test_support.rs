//! Monitors and configs shared by the tests of the bars glow.

use super::spec::BarsGlowSpec;
use crate::config::{BlackBarsConfig, BlackBarsMode, Config};
use crate::display::{MonitorInfo, PxRect};

pub fn monitor_at(left: i32) -> MonitorInfo {
    crate::display::test_support::monitor(
        &format!("M{left}"),
        PxRect::new(left, 0, 2560, 1440),
        false,
    )
}

pub fn spec_for(monitor: &MonitorInfo, bars: BlackBarsConfig) -> BarsGlowSpec {
    let mut config = Config::default();
    config.capture.black_bars = bars;
    BarsGlowSpec::new(monitor, &config)
}

pub fn manual(top: f32, left: f32) -> BlackBarsConfig {
    let mut bars = BlackBarsConfig {
        mode: BlackBarsMode::Manual,
        ..Default::default()
    };
    bars.manual.top = top;
    bars.manual.bottom = top;
    bars.manual.left = left;
    bars.manual.right = left;
    bars
}
