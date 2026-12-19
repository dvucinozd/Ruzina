//! One pixel of a waveform lane: which detail columns it shows, and how high it is drawn.
//! Kept apart from `slint_ui` so the PC tests reach it.
//!
//! A pixel that spans a detail column or more shows the loudest column whose middle it
//! holds, so a column lands in one pixel only. One
//! narrower, zoomed in, blends the two columns around its middle by distance, so the
//! shape slopes from column to column. Heights keep 256ths of a pixel, and the lane draws
//! the part past the last whole pixel as a blended edge pixel. Before, each pixel also took
//! the loudest of its two neighbours and a zoomed-in column was drawn flat: the owner saw
//! blocks where the peaks were (2026-12-20).

/// Pixels the loudest peak reaches past the centre line: the lane's height less 8, halved.
pub(crate) const HALF_MAX: u32 = 96;
/// The donor's loudness (of 31) from which a peak gets the white tip.
const TIP_LOUDNESS: u32 = 26;

/// The peak shown at lane pixel `at`, and the detail column whose colour it takes, for a
/// lane `lane_width` pixels wide over `window_ms` of a track whose `detail` has `rate_hz`
/// columns a second. `None` outside the track.
pub(crate) fn detail_at<T: Copy>(
    detail: &[T],
    peak: impl Fn(T) -> u16,
    rate_hz: u16,
    window_ms: i64,
    lane_width: i64,
    at: i64,
) -> Option<(u32, T)> {
    if rate_hz == 0 || at < 0 || window_ms <= 0 || lane_width <= 0 {
        return None;
    }
    // Where the pixel starts and ends, in thousandths of a detail column.
    let rate = i64::from(rate_hz);
    let from = at * window_ms * rate / lane_width;
    let to = (at + 1) * window_ms * rate / lane_width;
    let len = detail.len();
    let first = usize::try_from(from / 1_000).ok()?;
    if first >= len {
        return None;
    }
    if to - from >= 1_000 {
        // The columns whose middle (`i * 1000 + 500`) falls in the pixel: each column in
        // one pixel only, so a lone peak stays one pixel wide.
        let middle_from = usize::try_from((from + 499) / 1_000).ok()?;
        let middle_to = usize::try_from((to + 499) / 1_000).ok()?;
        let first = middle_from.min(len - 1);
        let last = middle_to.clamp(first + 1, len);
        return detail[first..last]
            .iter()
            .copied()
            .map(|column| (u32::from(peak(column)), column))
            .reduce(|best, next| if next.0 > best.0 { next } else { best });
    }
    // Column `i`'s middle is at `i * 1000 + 500`; before the first column's middle, the
    // first column alone.
    let middle = (from + to) / 2 - 500;
    let (near, between) = if middle < 0 {
        (0, 0)
    } else {
        (usize::try_from(middle / 1_000).ok()?, middle % 1_000)
    };
    let near = near.min(len - 1);
    let far = (near + 1).min(len - 1);
    let (near_peak, far_peak) = (i64::from(peak(detail[near])), i64::from(peak(detail[far])));
    let blended = near_peak + (far_peak - near_peak) * between / 1_000;
    let colour = if between < 500 {
        detail[near]
    } else {
        detail[far]
    };
    Some((blended as u32, colour))
}

/// A lane pixel's waveform: half height in whole pixels past the centre line (at least
/// 1, the centre line), the part of the next pixel it covers (of 256), colour and white
/// tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Column {
    pub(crate) half: u8,
    pub(crate) edge: u8,
    pub(crate) ink: u16,
    pub(crate) tipped: bool,
}

impl Column {
    /// The column for `peak` (0 to 65 535) in `ink`: up to [`HALF_MAX`] pixels past the
    /// centre line.
    pub(crate) fn new(peak: u32, ink: u16) -> Self {
        let peak = peak.min(65_535);
        let reach = peak * HALF_MAX * 256 / 65_535;
        let half = 1 + reach / 256;
        let loudness = (peak * 31 + 32_767) / 65_535;
        Self {
            half: half as u8,
            edge: (reach % 256) as u8,
            ink,
            tipped: loudness >= TIP_LOUDNESS && half >= 3,
        }
    }
}

/// `over` on `under`, `amount` of 256 of it, in RGB565: the lane's edge pixel.
pub(crate) const fn blend(over: u16, under: u16, amount: u8) -> u16 {
    let a = amount as u32;
    let o = over as u32;
    let u = under as u32;
    let r = (((o >> 11) & 0x1f) * a + ((u >> 11) & 0x1f) * (256 - a)) >> 8;
    let g = (((o >> 5) & 0x3f) * a + ((u >> 5) & 0x3f) * (256 - a)) >> 8;
    let b = ((o & 0x1f) * a + (u & 0x1f) * (256 - a)) >> 8;
    ((r << 11) | (g << 5) | b) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeSet;
    use alloc::vec::Vec;

    const WIDTH: i64 = 814;

    fn at(detail: &[u16], window_ms: i64, pixel: i64) -> Option<(u32, u16)> {
        detail_at(detail, |peak| peak, 150, window_ms, WIDTH, pixel)
    }

    /// Zoomed in (two beats at 125 BPM, about 5.6 pixels a column), the pixels from one
    /// column's middle to the next climb step by step, not flat then a jump.
    #[test]
    fn zoomed_in_the_shape_slopes_between_columns() {
        let detail = [0, 60_000, 0, 0];
        let window = 960;
        let heights: Vec<u32> = (0..12)
            .filter_map(|p| at(&detail, window, p))
            .map(|(peak, _)| peak)
            .collect();
        assert_eq!(heights.len(), 12);
        // Up to the loudest pixel and down after it, through at least four heights.
        let top = (0..heights.len()).max_by_key(|&i| heights[i]).unwrap();
        assert!(
            heights[..=top].windows(2).all(|w| w[0] <= w[1]),
            "{heights:?}"
        );
        assert!(
            heights[top..].windows(2).all(|w| w[0] >= w[1]),
            "{heights:?}"
        );
        let distinct = heights[..=top].iter().collect::<BTreeSet<_>>().len();
        assert!(distinct >= 4, "{heights:?}");
        // The colour is the nearer column's.
        assert_eq!(at(&[1, 2], window, 0).map(|(_, colour)| colour), Some(1));
    }

    /// Zoomed out (32 beats, about 0.7 pixels a column), a pixel shows its loudest column
    /// and a lone peak stays one pixel wide, not three.
    #[test]
    fn zoomed_out_a_peak_stays_narrow() {
        let mut detail = [1_000u16; 400];
        detail[200] = 65_535;
        let window = 15_360;
        let loud = (0..WIDTH)
            .filter(|&p| at(&detail, window, p).is_some_and(|(peak, _)| peak == 65_535))
            .count();
        assert_eq!(loud, 1);
    }

    #[test]
    fn outside_the_track_there_is_nothing() {
        let detail = [5u16; 10];
        assert_eq!(at(&detail, 960, -1), None);
        assert!(at(&detail, 960, 0).is_some());
        assert_eq!(at(&detail, 960, 1_000), None);
        assert_eq!(detail_at(&detail, |p| p, 0, 960, WIDTH, 0), None);
        assert_eq!(at(&[], 960, 0), None);
    }

    #[test]
    fn heights_keep_the_part_of_a_pixel() {
        assert_eq!(
            Column::new(0, 7),
            Column {
                half: 1,
                edge: 0,
                ink: 7,
                tipped: false
            }
        );
        let full = Column::new(65_535, 7);
        assert_eq!(
            (full.half, full.edge, full.tipped),
            (1 + HALF_MAX as u8, 0, true)
        );
        // Half a pixel's worth of peak covers half the edge pixel.
        let half_pixel = Column::new(65_535 / HALF_MAX / 2, 7);
        assert_eq!(half_pixel.half, 1);
        assert!((120..=136).contains(&half_pixel.edge), "{half_pixel:?}");
        assert!(!Column::new(65_535 * 25 / 31, 7).tipped);
        assert!(Column::new(65_535 * 26 / 31, 7).tipped);
    }

    #[test]
    fn blend_runs_from_under_to_over() {
        let (white, black) = (0xffff, 0x0000);
        assert_eq!(blend(white, black, 0), black);
        assert_eq!(blend(white, 0x1234, 0), 0x1234);
        let most = blend(white, black, 255);
        assert_eq!((most >> 11, most >> 5 & 0x3f, most & 0x1f), (30, 62, 30));
        let half = blend(white, black, 128);
        assert_eq!((half >> 11, half >> 5 & 0x3f, half & 0x1f), (15, 31, 15));
    }
}
