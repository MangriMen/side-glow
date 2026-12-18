use super::MonitorInfo;

/// Identical models get the same friendly name; add the display number to tell them apart.
pub fn disambiguate_names(monitors: &mut [MonitorInfo]) {
    let names: Vec<String> = monitors.iter().map(|m| m.id.name.clone()).collect();
    for monitor in monitors.iter_mut() {
        if names.iter().filter(|n| **n == monitor.id.name).count() > 1 {
            let number = monitor.id.device_name.trim_start_matches(r"\\.\");
            monitor.id.name = format!("{} ({number})", monitor.id.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::PxRect;
    use crate::display::test_support;

    /// Same-model monitors share the name, so the device is given apart from it.
    fn monitor(name: &str, device: &str) -> MonitorInfo {
        let mut monitor = test_support::monitor(name, PxRect::default(), false);
        monitor.id.device_name = device.into();
        monitor
    }

    #[test]
    fn identical_names_get_the_display_number() {
        let mut monitors = [
            monitor("DELL U2720Q", r"\\.\DISPLAY1"),
            monitor("DELL U2720Q", r"\\.\DISPLAY3"),
            monitor("LG HDR 4K", r"\\.\DISPLAY2"),
        ];
        disambiguate_names(&mut monitors);
        assert_eq!(monitors[0].id.name, "DELL U2720Q (DISPLAY1)");
        assert_eq!(monitors[1].id.name, "DELL U2720Q (DISPLAY3)");
        assert_eq!(monitors[2].id.name, "LG HDR 4K");
    }
}
