//! The pure decisions of an overlay window: when to show it, how long to look for its native
//! window, and when its placement is done. No egui and no Win32 here, so they are tested alone.

use crate::display::PxRect;
use std::time::{Duration, Instant};

/// Time after which a hidden overlay is shown even if no frame was seen rendered, so a
/// window can't stay invisible for good.
pub const SHOW_FALLBACK: Duration = Duration::from_secs(1);
/// Placement corrections to try before giving up (e.g. if Windows refuses the size).
pub const MAX_CORRECTIONS: u32 = 8;
/// Passes to look for the window of a new overlay before giving up on tuning it.
pub const MAX_SEARCHES: u32 = 5;

/// What a pass does with the visibility of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing to change.
    Stay,
    /// Hide the window. It is shown again only after a frame of the new content.
    Hide,
    /// Show the window.
    Show,
    /// Keep it hidden and look again at the next pass, which is to come soon.
    Wait,
}

/// Whether the window is shown, and since when it waits to be.
///
/// A new window starts hidden and is shown once a frame of its own was rendered: shown
/// earlier, Windows keeps painting its initial surface opaque white over the part of the
/// window that existed at creation, whatever the swapchain alpha says.
#[derive(Default)]
pub struct Visibility {
    shown: bool,
    /// The first pass of the window while it waits to be shown.
    waiting_since: Option<Instant>,
}

impl Visibility {
    /// Whether the window already is as `suspended` wants it, so `step` has nothing to do.
    pub fn settled(&self, suspended: bool) -> bool {
        self.shown != suspended
    }

    /// `suspended`: the window is kept but must be hidden. `rendered`: a frame of the window
    /// was seen rendered since it was last hidden. `may_show`: nothing else holds the window
    /// back (one that must be excluded from capture is shown only once it is).
    pub fn step(&mut self, suspended: bool, rendered: bool, may_show: bool, now: Instant) -> Step {
        if suspended {
            if !self.shown {
                return Step::Stay;
            }
            self.shown = false;
            self.waiting_since = None;
            return Step::Hide;
        }
        if self.shown {
            return Step::Stay;
        }
        let since = *self.waiting_since.get_or_insert(now);
        let ready = rendered || now.saturating_duration_since(since) >= SHOW_FALLBACK;
        if ready && may_show {
            self.shown = true;
            Step::Show
        } else {
            Step::Wait
        }
    }
}

/// The search for the native window of a new overlay, which may not exist yet on its first
/// pass, so a miss is retried once per pass. Asked only while the window is not found.
#[derive(Default)]
pub struct Search {
    tries: u32,
}

/// One look for the window in a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// A miss now is the last one of a search that gives up, so it is worth a warning.
    pub last: bool,
}

impl Search {
    /// Whether to look in this pass. A window that must be excluded from the capture is
    /// looked for until it is found (it stays hidden meanwhile); others for `MAX_SEARCHES`
    /// passes.
    pub fn next(&mut self, required: bool) -> Option<Look> {
        if !required && self.tries >= MAX_SEARCHES {
            return None;
        }
        self.tries = self.tries.saturating_add(1);
        Some(Look {
            last: self.tries == MAX_SEARCHES,
        })
    }
}

/// Counts the corrections made to bring a window onto its rectangle; a new rectangle starts
/// the count over.
#[derive(Default)]
pub struct Corrections {
    target: Option<PxRect>,
    made: u32,
}

impl Corrections {
    /// Starts over if `target` is new; returns whether a correction may still be made.
    pub fn may_correct(&mut self, target: PxRect) -> bool {
        if self.target != Some(target) {
            self.target = Some(target);
            self.made = 0;
        }
        self.made < MAX_CORRECTIONS
    }

    /// Counts a correction; returns whether it was the last one allowed.
    pub fn count(&mut self) -> bool {
        self.made += 1;
        self.made == MAX_CORRECTIONS
    }

    /// Makes no more corrections until the target changes.
    pub fn finish(&mut self) {
        self.made = MAX_CORRECTIONS;
    }

    pub fn made(&self) -> u32 {
        self.made
    }
}

/// Whether the window is on its rectangle, give or take a pixel of rounding on each edge.
pub fn placement_matches(actual: PxRect, wanted: PxRect) -> bool {
    let close = |a: i32, b: i32| (a - b).abs() <= 1;
    close(actual.left, wanted.left)
        && close(actual.top, wanted.top)
        && close(actual.right, wanted.right)
        && close(actual.bottom, wanted.bottom)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECT: PxRect = PxRect {
        left: 0,
        top: 0,
        right: 100,
        bottom: 50,
    };

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn a_new_window_waits_for_its_first_frame() {
        let start = Instant::now();
        let mut vis = Visibility::default();
        assert_eq!(vis.step(false, false, true, start), Step::Wait);
        assert_eq!(vis.step(false, false, true, at(start, 500)), Step::Wait);
        assert_eq!(vis.step(false, true, true, at(start, 600)), Step::Show);
        assert_eq!(vis.step(false, true, true, at(start, 700)), Step::Stay);
    }

    #[test]
    fn a_window_without_a_seen_frame_is_shown_after_the_fallback() {
        let start = Instant::now();
        let mut vis = Visibility::default();
        assert_eq!(vis.step(false, false, true, start), Step::Wait);
        let almost = SHOW_FALLBACK.saturating_sub(Duration::from_millis(1));
        assert_eq!(vis.step(false, false, true, start + almost), Step::Wait);
        assert_eq!(
            vis.step(false, false, true, start + SHOW_FALLBACK),
            Step::Show
        );
    }

    #[test]
    fn a_window_held_back_is_not_shown_even_after_the_fallback() {
        let start = Instant::now();
        let mut vis = Visibility::default();
        assert_eq!(vis.step(false, true, false, start), Step::Wait);
        assert_eq!(vis.step(false, true, false, at(start, 5000)), Step::Wait);
        assert_eq!(vis.step(false, true, true, at(start, 5001)), Step::Show);
    }

    #[test]
    fn a_suspended_window_is_hidden_once() {
        let start = Instant::now();
        let mut vis = Visibility::default();
        assert_eq!(vis.step(true, false, true, start), Step::Stay);
        assert_eq!(vis.step(false, true, true, start), Step::Show);
        assert_eq!(vis.step(true, true, true, at(start, 10)), Step::Hide);
        assert_eq!(vis.step(true, true, true, at(start, 20)), Step::Stay);
    }

    #[test]
    fn a_resumed_window_waits_again_with_a_new_fallback() {
        let start = Instant::now();
        let mut vis = Visibility::default();
        assert_eq!(vis.step(false, false, true, start), Step::Wait);
        assert_eq!(
            vis.step(false, false, true, start + SHOW_FALLBACK),
            Step::Show
        );
        assert_eq!(vis.step(true, false, true, at(start, 5000)), Step::Hide);
        // The fallback counts from the first pass after the resume, not from the first one.
        assert_eq!(vis.step(false, false, true, at(start, 6000)), Step::Wait);
        assert_eq!(vis.step(false, false, true, at(start, 6999)), Step::Wait);
        assert_eq!(vis.step(false, false, true, at(start, 7000)), Step::Show);
    }

    #[test]
    fn the_search_gives_up_after_a_few_passes() {
        let mut search = Search::default();
        let lasts: Vec<_> = std::iter::from_fn(|| search.next(false))
            .take(10)
            .map(|look| look.last)
            .collect();
        let mut expected = vec![false; MAX_SEARCHES as usize];
        expected[MAX_SEARCHES as usize - 1] = true;
        assert_eq!(lasts, expected);
        assert_eq!(search.next(false), None);
    }

    #[test]
    fn a_required_search_goes_on_and_warns_once() {
        let mut search = Search::default();
        let warnings = (0..20)
            .filter_map(|_| search.next(true))
            .filter(|look| look.last)
            .count();
        assert_eq!(warnings, 1);
        assert_eq!(search.next(true), Some(Look { last: false }));
    }

    #[test]
    fn a_settled_window_needs_no_step() {
        let mut vis = Visibility::default();
        assert!(vis.settled(true));
        assert!(!vis.settled(false));
        vis.step(false, true, true, Instant::now());
        assert!(vis.settled(false));
        assert!(!vis.settled(true));
    }

    #[test]
    fn corrections_stop_at_the_limit_and_start_over_for_a_new_target() {
        let mut fixes = Corrections::default();
        for made in 1..=MAX_CORRECTIONS {
            assert!(fixes.may_correct(RECT));
            assert_eq!(fixes.count(), made == MAX_CORRECTIONS);
        }
        assert!(!fixes.may_correct(RECT));
        let moved = PxRect { left: 10, ..RECT };
        assert!(fixes.may_correct(moved));
        assert_eq!(fixes.made(), 0);
    }

    #[test]
    fn finished_corrections_wait_for_a_new_target() {
        let mut fixes = Corrections::default();
        assert!(fixes.may_correct(RECT));
        fixes.finish();
        assert!(!fixes.may_correct(RECT));
        assert!(fixes.may_correct(PxRect { top: 1, ..RECT }));
    }

    #[test]
    fn placement_allows_a_pixel_of_rounding_on_each_edge() {
        assert!(placement_matches(RECT, RECT));
        let shifted = PxRect {
            left: -1,
            top: 1,
            right: 101,
            bottom: 49,
        };
        assert!(placement_matches(shifted, RECT));
        assert!(!placement_matches(PxRect { left: 2, ..RECT }, RECT));
        assert!(!placement_matches(PxRect { bottom: 52, ..RECT }, RECT));
        // Eight pixels larger on every side, as seen after a monitor came back.
        let spilled = PxRect {
            left: -8,
            top: -8,
            right: 108,
            bottom: 58,
        };
        assert!(!placement_matches(spilled, RECT));
    }
}
