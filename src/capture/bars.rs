//! Finds black bars (letterbox, pillarbox) in a few lines read from a captured frame, and
//! keeps the result steady across frames.
//!
//! Everything here works on plain brightness bytes, so it needs neither the GPU nor a frame.
//! A "column" runs from the top to the bottom of the frame and shows the bars above and
//! below the picture; a "row" runs from left to right and shows those on the sides.

use crate::config::BlackBarsConfig;
use crate::display::layout::{Insets, max_inset};
use std::time::{Duration, Instant};

/// How many columns and how many rows are read.
pub const LINES: usize = 5;
/// Where the lines are, as fractions of the frame width (columns) or height (rows).
pub const LINE_POSITIONS: [f32; LINES] = [0.1, 0.3, 0.5, 0.7, 0.9];
/// The bars are looked for this often. A bar is a property of the picture, which changes
/// rarely, and the result has to hold for several readings before it is used anyway.
pub const DETECT_INTERVAL: Duration = Duration::from_millis(250);

/// A line that is black from end to end says nothing about the bars (it may be a dark scene,
/// or a line that runs through a bar), so it is left out. With fewer lines than this left,
/// there is no reading.
const MIN_LINES: usize = 3;
/// Readings in a row that have to agree before the bars change. A false change back to the
/// whole frame lets the black into the capture zones, so it is as slow as a false change
/// to bars; subtitles and player controls come and go within a second or so.
const SETTLE_READINGS: u32 = 4;
/// Readings this close (in pixels) are the same reading.
const SAME_PX: u32 = 2;
/// The outermost pixels of a line are not looked at: a one pixel window border or an
/// artifact of the display at the edge of the frame is not part of the picture. Not applied to
/// lines too short to spare them.
const EDGE_GUARD: usize = 2;
/// A run of agreeing readings is dropped if the next one comes later than this: a few
/// matches far apart say nothing about the picture.
const STALE: Duration = Duration::from_secs(2);

/// The position of line `index` along an axis of `len` pixels.
pub fn line_position(index: usize, len: u32) -> u32 {
    ((LINE_POSITIONS[index] * len as f32) as u32).min(len.saturating_sub(1))
}

/// The brightness of a pixel: its largest color channel. The order of the channels and the
/// alpha byte don't matter.
fn brightness(pixel: &[u8]) -> u8 {
    pixel[0].max(pixel[1]).max(pixel[2])
}

/// Brightness of the first `count` pixel columns of 4-byte pixels (`data` is padded to
/// `row_pitch` bytes per row), one `Vec` per column, `height` pixels each.
pub fn extract_columns(data: &[u8], row_pitch: usize, count: usize, height: usize) -> Vec<Vec<u8>> {
    (0..count)
        .map(|x| {
            (0..height)
                .map(|y| brightness(&data[y * row_pitch + x * 4..]))
                .collect()
        })
        .collect()
}

/// Brightness of the first `count` pixel rows, one `Vec` per row, `width` pixels each.
pub fn extract_rows(data: &[u8], row_pitch: usize, width: usize, count: usize) -> Vec<Vec<u8>> {
    (0..count)
        .map(|y| {
            (0..width)
                .map(|x| brightness(&data[y * row_pitch + x * 4..]))
                .collect()
        })
        .collect()
}

/// How many pixels are black at the start and at the end of a line, or `None` if the whole
/// line is black. A pixel is black up to and including `threshold`. The outermost
/// `EDGE_GUARD` pixels are skipped: a line that is lit from there on has no bar.
pub fn scan_line(line: &[u8], threshold: u32) -> Option<(u32, u32)> {
    let guard = if line.len() >= 16 * EDGE_GUARD {
        EDGE_GUARD
    } else {
        0
    };
    let inner = &line[guard..line.len() - guard];
    let lit = |&b: &u8| u32::from(b) > threshold;
    let first = inner.iter().position(lit)?;
    let last = inner.iter().rposition(lit)?;
    // `first` and `last` count from the guard; a lit pixel right behind it means no bar.
    let start = if first == 0 { 0 } else { first + guard };
    let end = inner.len() - 1 - last;
    let end = if end == 0 { 0 } else { end + guard };
    Some((start as u32, end as u32))
}

fn median(values: &mut [u32]) -> u32 {
    values.sort_unstable();
    values[values.len() / 2]
}

/// The bar on both sides of an axis, from the lines that cross it. `None` when the lines
/// don't say: too few of them show anything, or the two sides differ. Pictures are centered,
/// so a bar that is thicker on one side is subtitles, a logo, player controls or a dark sky,
/// not a bar.
fn axis_reading(lines: &[Vec<u8>], cfg: &BlackBarsConfig) -> Option<u32> {
    let len = u32::try_from(lines.first()?.len()).ok()?;
    let (mut starts, mut ends): (Vec<u32>, Vec<u32>) = lines
        .iter()
        .filter_map(|line| scan_line(line, cfg.threshold))
        .unzip();
    if starts.len() < MIN_LINES {
        return None;
    }
    let (start, end) = (median(&mut starts), median(&mut ends));
    // One percent of the axis, but never less than the jitter of the edge itself.
    if start.abs_diff(end) > (len / 100).max(SAME_PX) {
        return None;
    }
    let bar = start.min(end);
    if (bar as f32) < cfg.min_size_pct / 100.0 * len as f32 {
        return Some(0);
    }
    Some(bar.min(max_inset(len)))
}

/// What one reading of the lines says about each axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// Bar above and below the picture.
    pub vertical: Option<u32>,
    /// Bar left and right of the picture.
    pub horizontal: Option<u32>,
}

/// Reads the bars from `columns` (each as tall as the frame) and `rows` (each as wide).
pub fn detect(columns: &[Vec<u8>], rows: &[Vec<u8>], cfg: &BlackBarsConfig) -> Reading {
    Reading {
        vertical: axis_reading(columns, cfg),
        horizontal: axis_reading(rows, cfg),
    }
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
    value: u32,
    grows: bool,
    count: u32,
    last: Instant,
}

/// The bar of one axis, changed only by readings that agree for a while.
#[derive(Debug, Default)]
struct AxisTracker {
    current: u32,
    candidate: Option<Candidate>,
}

impl AxisTracker {
    fn update(&mut self, reading: Option<u32>, now: Instant) {
        // No reading changes nothing, neither the bar nor the run of agreeing readings.
        let Some(value) = reading else { return };
        if value.abs_diff(self.current) <= SAME_PX {
            self.candidate = None;
            return;
        }
        let grows = value > self.current;
        let next = match self.candidate {
            Some(c)
                if c.grows == grows
                    && value.abs_diff(c.value) <= SAME_PX
                    && now.saturating_duration_since(c.last) <= STALE =>
            {
                Candidate {
                    // The value closer to the current bar is the safer one either way.
                    value: if grows {
                        c.value.min(value)
                    } else {
                        c.value.max(value)
                    },
                    count: c.count + 1,
                    last: now,
                    ..c
                }
            }
            _ => Candidate {
                value,
                grows,
                count: 1,
                last: now,
            },
        };
        if next.count >= SETTLE_READINGS {
            self.current = next.value;
            self.candidate = None;
        } else {
            self.candidate = Some(next);
        }
    }
}

/// The bars of one captured monitor, found automatically.
#[derive(Debug, Default)]
pub struct BarsTracker {
    vertical: AxisTracker,
    horizontal: AxisTracker,
}

impl BarsTracker {
    pub fn update(&mut self, reading: Reading, now: Instant) {
        self.vertical.update(reading.vertical, now);
        self.horizontal.update(reading.horizontal, now);
    }

    /// Back to no bars, for when the frame changes size or the detection is switched off.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn insets(&self) -> Insets {
        Insets::symmetric(self.vertical.current, self.horizontal.current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BRIGHT: u8 = 180;

    fn cfg() -> BlackBarsConfig {
        BlackBarsConfig {
            threshold: 24,
            min_size_pct: 1.0,
            ..Default::default()
        }
    }

    /// A line `len` long with `before` black pixels, `after` black pixels, and `BRIGHT` between.
    fn line(len: usize, before: usize, after: usize) -> Vec<u8> {
        let mut line = vec![BRIGHT; len];
        line[..before].fill(0);
        line[len - after..].fill(0);
        line
    }

    fn lines(len: usize, before: usize, after: usize) -> Vec<Vec<u8>> {
        vec![line(len, before, after); LINES]
    }

    #[test]
    fn scan_counts_black_from_both_ends() {
        assert_eq!(scan_line(&line(100, 10, 20), 24), Some((10, 20)));
        assert_eq!(scan_line(&line(100, 0, 0), 24), Some((0, 0)));
        assert_eq!(scan_line(&[0; 50], 24), None);
        assert_eq!(scan_line(&[], 24), None);
        // The picture reaches the very edge on one side only.
        assert_eq!(scan_line(&line(100, 0, 7), 24), Some((0, 7)));
    }

    #[test]
    fn a_border_at_the_edge_of_the_frame_is_not_the_picture() {
        // A one pixel window border, gray like the real one on the display.
        let mut l = line(2560, 320, 320);
        l[0] = 78;
        l[2559] = 80;
        assert_eq!(scan_line(&l, 24), Some((320, 320)));
        // Without a bar the border doesn't make one either.
        let mut l = vec![BRIGHT; 2560];
        l[0] = 0;
        l[1] = 0;
        assert_eq!(scan_line(&l, 24), Some((0, 0)));
        // Two black pixels are as good as none; three are the start of a bar.
        l[2] = 0;
        assert_eq!(scan_line(&l, 24), Some((3, 0)));
    }

    #[test]
    fn the_threshold_itself_is_black() {
        let mut l = vec![0u8; 10];
        l[4] = 24;
        l[5] = 24;
        assert_eq!(scan_line(&l, 24), None);
        l[5] = 25;
        assert_eq!(scan_line(&l, 24), Some((5, 4)));
        // Limited-range black (16) is black with the default threshold, not with 15.
        assert_eq!(scan_line(&[16, 16, 200, 16, 16], 24), Some((2, 2)));
        assert_eq!(scan_line(&[16, 16, 200, 16, 16], 15), Some((0, 0)));
    }

    #[test]
    fn a_letterbox_is_found_on_the_vertical_axis_only() {
        let columns = lines(1080, 130, 130);
        let rows = lines(1920, 0, 0);
        assert_eq!(
            detect(&columns, &rows, &cfg()),
            Reading {
                vertical: Some(130),
                horizontal: Some(0)
            }
        );
    }

    #[test]
    fn a_pillarbox_is_found_on_the_horizontal_axis_only() {
        // 4:3 on a 16:9 screen: 240 px on each side.
        let columns = lines(1080, 0, 0);
        let rows = lines(1920, 240, 240);
        assert_eq!(
            detect(&columns, &rows, &cfg()),
            Reading {
                vertical: Some(0),
                horizontal: Some(240)
            }
        );
    }

    #[test]
    fn bars_on_both_axes_are_found() {
        // A small video in the middle of the screen.
        let columns = vec![
            line(1080, 300, 300),
            line(1080, 300, 300),
            line(1080, 300, 300),
            line(1080, 300, 300),
            line(1080, 300, 300),
        ];
        let rows = lines(1920, 500, 500);
        let reading = detect(&columns, &rows, &cfg());
        assert_eq!(reading.vertical, Some(300));
        assert_eq!(reading.horizontal, Some(500));
    }

    #[test]
    fn one_bright_column_does_not_hide_the_bars() {
        // Credits or a logo run through the bar on one column.
        let mut columns = lines(1080, 130, 130);
        columns[2] = line(1080, 0, 0);
        assert_eq!(detect(&columns, &[], &cfg()).vertical, Some(130));
    }

    #[test]
    fn noise_in_the_edge_does_not_move_the_median() {
        let columns = vec![
            line(1080, 130, 130),
            line(1080, 131, 129),
            line(1080, 129, 131),
            line(1080, 130, 130),
            line(1080, 140, 128),
        ];
        let bar = detect(&columns, &[], &cfg()).vertical.unwrap();
        assert!((129..=131).contains(&bar), "{bar}");
    }

    #[test]
    fn a_gradient_fading_out_of_black_is_measured_at_the_threshold() {
        let mut l = vec![BRIGHT; 1000];
        for (i, px) in l.iter_mut().take(100).enumerate() {
            // 0 at the edge up to 100 at pixel 99: bright (> 24) from pixel 25 on.
            *px = i as u8;
        }
        l[900..].fill(0);
        // 25 pixels of gradient are still black, then the picture; 100 px at the bottom.
        assert_eq!(scan_line(&l, 24), Some((25, 100)));
        // The two sides differ, so it is no bar.
        assert_eq!(detect(&vec![l; LINES], &[], &cfg()).vertical, None);
    }

    #[test]
    fn a_black_frame_says_nothing() {
        let columns = vec![vec![0; 1080]; LINES];
        assert_eq!(detect(&columns, &columns, &cfg()), Reading::default());
    }

    #[test]
    fn black_lines_are_left_out_and_too_few_lines_say_nothing() {
        // Three lines show the picture, two are black all along.
        let mut columns = lines(1080, 130, 130);
        columns[0] = vec![0; 1080];
        columns[4] = vec![0; 1080];
        assert_eq!(detect(&columns, &[], &cfg()).vertical, Some(130));
        // Only two are left: a dark scene with one bright object must not become a bar.
        columns[2] = vec![0; 1080];
        assert_eq!(detect(&columns, &[], &cfg()).vertical, None);
    }

    #[test]
    fn uneven_bars_are_not_bars() {
        // Subtitles in the lower bar, or a dark sky at the top.
        assert_eq!(detect(&lines(1080, 130, 60), &[], &cfg()).vertical, None);
        assert_eq!(detect(&lines(1080, 20, 130), &[], &cfg()).vertical, None);
        // A difference within one percent of the axis is edge jitter.
        assert_eq!(
            detect(&lines(1080, 130, 138), &[], &cfg()).vertical,
            Some(130)
        );
    }

    #[test]
    fn thin_bars_are_ignored() {
        // 1% of 1080 is 10.8 px.
        assert_eq!(detect(&lines(1080, 10, 10), &[], &cfg()).vertical, Some(0));
        assert_eq!(detect(&lines(1080, 11, 11), &[], &cfg()).vertical, Some(11));
        let wide = BlackBarsConfig {
            min_size_pct: 5.0,
            ..cfg()
        };
        assert_eq!(detect(&lines(1080, 50, 50), &[], &wide).vertical, Some(0));
    }

    #[test]
    fn a_bar_is_limited_to_two_fifths() {
        assert_eq!(
            detect(&lines(1000, 450, 450), &[], &cfg()).vertical,
            Some(400)
        );
    }

    #[test]
    fn tiny_frames_do_not_panic() {
        for len in 0..4 {
            let columns = vec![vec![BRIGHT; len]; LINES];
            let _ = detect(&columns, &columns, &cfg());
        }
        assert_eq!(line_position(4, 1), 0);
        assert_eq!(line_position(4, 2), 1);
        assert_eq!(line_position(0, 1000), 100);
        assert_eq!(line_position(4, 1080), 972);
        assert_eq!(line_position(2, 0), 0);
    }

    #[test]
    fn lines_come_from_padded_pixels_in_any_channel_order() {
        // 3 px wide, 2 rows, rows padded to 16 bytes; the alpha byte is bright everywhere.
        let mut data = vec![0xEE; 32];
        let mut set =
            |x: usize, y: usize, px: [u8; 4]| data[y * 16 + x * 4..][..4].copy_from_slice(&px);
        set(0, 0, [0, 0, 0, 255]);
        set(1, 0, [10, 90, 20, 255]);
        set(2, 0, [200, 0, 0, 255]);
        set(0, 1, [0, 0, 77, 255]);
        set(1, 1, [0, 0, 0, 255]);
        set(2, 1, [0, 66, 0, 255]);
        assert_eq!(
            extract_rows(&data, 16, 3, 2),
            vec![vec![0, 90, 200], vec![77, 0, 66]]
        );
        assert_eq!(
            extract_columns(&data, 16, 3, 2),
            vec![vec![0, 77], vec![90, 0], vec![200, 66]]
        );
        // Black with a bright alpha is still black.
        assert_eq!(
            scan_line(&extract_rows(&data, 16, 3, 1)[0], 24),
            Some((1, 0))
        );
    }

    // --- the tracker ---

    fn feed(tracker: &mut BarsTracker, vertical: Option<u32>, times: u32, at: &mut Instant) {
        for _ in 0..times {
            *at += DETECT_INTERVAL;
            tracker.update(
                Reading {
                    vertical,
                    horizontal: None,
                },
                *at,
            );
        }
    }

    #[test]
    fn bars_appear_after_several_agreeing_readings() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(130), SETTLE_READINGS - 1, &mut now);
        assert_eq!(tracker.insets(), Insets::default());
        feed(&mut tracker, Some(130), 1, &mut now);
        assert_eq!(tracker.insets(), Insets::symmetric(130, 0));
    }

    #[test]
    fn bars_go_away_after_several_agreeing_readings() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(130), SETTLE_READINGS, &mut now);
        feed(&mut tracker, Some(0), SETTLE_READINGS - 1, &mut now);
        assert_eq!(tracker.insets().top, 130);
        feed(&mut tracker, Some(0), 1, &mut now);
        assert_eq!(tracker.insets().top, 0);
    }

    #[test]
    fn jitter_of_a_pixel_or_two_changes_nothing() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(130), SETTLE_READINGS, &mut now);
        for v in [131, 129, 132, 128, 130, 131] {
            feed(&mut tracker, Some(v), 3, &mut now);
        }
        assert_eq!(tracker.insets().top, 130);
    }

    #[test]
    fn readings_that_disagree_do_not_add_up() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(130), SETTLE_READINGS, &mut now);
        // Subtitles flicker the bar between three values: nothing settles.
        for _ in 0..10 {
            feed(&mut tracker, Some(80), 2, &mut now);
            feed(&mut tracker, Some(40), 2, &mut now);
            feed(&mut tracker, Some(100), 2, &mut now);
        }
        assert_eq!(tracker.insets().top, 130);
        // A return to the current bar ends a run too.
        feed(&mut tracker, Some(0), SETTLE_READINGS - 1, &mut now);
        feed(&mut tracker, Some(130), 1, &mut now);
        feed(&mut tracker, Some(0), SETTLE_READINGS - 1, &mut now);
        assert_eq!(tracker.insets().top, 130);
    }

    #[test]
    fn no_reading_keeps_both_the_bar_and_the_run() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(130), SETTLE_READINGS, &mut now);
        feed(&mut tracker, Some(0), SETTLE_READINGS - 2, &mut now);
        // A dark scene: no readings for a while (shorter than the stale time).
        feed(&mut tracker, None, 3, &mut now);
        assert_eq!(tracker.insets().top, 130);
        feed(&mut tracker, Some(0), 2, &mut now);
        assert_eq!(tracker.insets().top, 0);
    }

    #[test]
    fn matches_far_apart_do_not_add_up() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(130), SETTLE_READINGS - 1, &mut now);
        now += Duration::from_secs(30);
        feed(&mut tracker, Some(130), 1, &mut now);
        assert_eq!(tracker.insets().top, 0);
        feed(&mut tracker, Some(130), SETTLE_READINGS - 1, &mut now);
        assert_eq!(tracker.insets().top, 130);
    }

    #[test]
    fn the_axes_settle_on_their_own() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        for _ in 0..SETTLE_READINGS {
            now += DETECT_INTERVAL;
            tracker.update(
                Reading {
                    vertical: Some(0),
                    horizontal: Some(240),
                },
                now,
            );
        }
        assert_eq!(tracker.insets(), Insets::symmetric(0, 240));
    }

    #[test]
    fn a_change_of_direction_starts_a_new_run() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(100), SETTLE_READINGS, &mut now);
        feed(&mut tracker, Some(150), SETTLE_READINGS - 1, &mut now);
        feed(&mut tracker, Some(50), 1, &mut now);
        assert_eq!(tracker.insets().top, 100);
        feed(&mut tracker, Some(50), SETTLE_READINGS - 1, &mut now);
        assert_eq!(tracker.insets().top, 50);
    }

    #[test]
    fn the_safer_value_of_a_run_is_taken() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(100), SETTLE_READINGS, &mut now);
        // Shrinking: the bigger remaining bar is used.
        for v in [60, 61, 62, 61] {
            feed(&mut tracker, Some(v), 1, &mut now);
        }
        assert_eq!(tracker.insets().top, 62);
        // Growing: the smaller one.
        for v in [200, 199, 201, 199] {
            feed(&mut tracker, Some(v), 1, &mut now);
        }
        assert_eq!(tracker.insets().top, 199);
    }

    #[test]
    fn reset_forgets_the_bars() {
        let mut tracker = BarsTracker::default();
        let mut now = Instant::now();
        feed(&mut tracker, Some(130), SETTLE_READINGS, &mut now);
        tracker.reset();
        assert_eq!(tracker.insets(), Insets::default());
        // A run that was in progress is gone too.
        feed(&mut tracker, Some(130), SETTLE_READINGS - 1, &mut now);
        assert_eq!(tracker.insets(), Insets::default());
    }
}
