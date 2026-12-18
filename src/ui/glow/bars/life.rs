//! What decides whether the window of a source is shown.

use std::time::{Duration, Instant};

/// How long the window stays shown after the last bar went (the bars of Auto blink while
/// the picture fades through black). Then it is hidden, not closed (see `BarsGlows::plan`):
/// a topmost window that stays shown costs a game or a player below it its direct flip.
pub const BARS_GRACE: Duration = Duration::from_secs(3);

/// Whether the window of a source is shown, given whether it has anything to draw and when
/// it had last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Life {
    pub last_seen: Option<Instant>,
    pub show: bool,
    /// When to look again if the window is only waiting out the grace.
    pub wake_in: Option<Duration>,
}

pub fn window_life(has_bars: bool, last_seen: Option<Instant>, now: Instant) -> Life {
    if has_bars {
        return Life {
            last_seen: Some(now),
            show: true,
            wake_in: None,
        };
    }
    let left = last_seen.map(|seen| BARS_GRACE.saturating_sub(now.saturating_duration_since(seen)));
    match left.filter(|left| !left.is_zero()) {
        Some(left) => Life {
            last_seen,
            show: true,
            wake_in: Some(left),
        },
        _ => Life {
            last_seen: None,
            show: false,
            wake_in: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_stays_for_the_grace_after_the_last_bar() {
        let t0 = Instant::now();
        let secs = |s| t0 + Duration::from_secs(s);

        let shown = window_life(true, None, t0);
        assert!(shown.show && shown.wake_in.is_none());
        assert_eq!(shown.last_seen, Some(t0));

        let waiting = window_life(false, shown.last_seen, secs(1));
        assert!(waiting.show);
        assert_eq!(
            waiting.wake_in,
            Some(BARS_GRACE.saturating_sub(Duration::from_secs(1)))
        );
        // Waiting does not move the time the bars were last seen.
        assert_eq!(waiting.last_seen, Some(t0));

        let gone = window_life(false, waiting.last_seen, t0 + BARS_GRACE);
        assert!(!gone.show && gone.last_seen.is_none() && gone.wake_in.is_none());

        // Bars back during the grace: the window never went.
        assert!(window_life(true, waiting.last_seen, secs(2)).show);
        // Never had bars: nothing shown, nothing to wait for.
        assert_eq!(
            window_life(false, None, t0),
            Life {
                last_seen: None,
                show: false,
                wake_in: None
            }
        );
    }
}
