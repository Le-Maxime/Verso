//! Hidden sections (marked non-linear notes and manual Contents exclusions)
//! and the main-text counts derived from them.

#![allow(dead_code)] // Wired into the reader screen in Phase 2.

/// Merged, sorted, non-overlapping hidden character ranges `[start, end)` in
/// raw book offsets.
///
/// Main offset, main length and main progress derive from these ranges so
/// marked and manual sections share one model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    ranges: Vec<(u64, u64)>,
    /// Prefix sums of hidden character counts before each range: `prefix[i]`
    /// is the total hidden characters in `ranges[..i]`.
    prefix: Vec<u64>,
}

impl Hidden {
    /// Builds a `Hidden` model from arbitrary `[start, end)` raw character
    /// ranges, dropping empty ones and merging overlapping or adjacent ranges.
    pub fn new(ranges: impl IntoIterator<Item = (u64, u64)>) -> Self {
        let mut raw: Vec<(u64, u64)> = ranges.into_iter().filter(|&(s, e)| s < e).collect();
        raw.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(raw.len());
        for (start, end) in raw {
            if let Some(last) = merged.last_mut()
                && start <= last.1
            {
                last.1 = last.1.max(end);
            } else {
                merged.push((start, end));
            }
        }
        let mut prefix = Vec::with_capacity(merged.len() + 1);
        prefix.push(0);
        let mut acc = 0u64;
        for &(start, end) in &merged {
            acc = acc.saturating_add(end - start);
            prefix.push(acc);
        }
        Self { ranges: merged, prefix }
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn ranges(&self) -> &[(u64, u64)] {
        &self.ranges
    }

    /// Raw character offset mapped onto the main text: raw minus hidden
    /// characters before it, or the range's start when inside a hidden range.
    pub fn main_offset(&self, raw: u64) -> u64 {
        let idx = self.ranges.partition_point(|&(start, _)| start <= raw);
        if idx == 0 {
            return raw;
        }
        let (start, end) = self.ranges[idx - 1];
        if raw < end { start - self.prefix[idx - 1] } else { raw - self.prefix[idx] }
    }

    /// Main-text character length: `raw_length` minus hidden characters within
    /// `0..raw_length`.
    pub fn main_length(&self, raw_length: u64) -> u64 {
        self.main_offset(raw_length)
    }

    /// Main-text progress in basis points (`0..=10_000`).
    pub fn main_progress(&self, raw_offset: u64, raw_length: u64) -> u32 {
        let main_len = self.main_length(raw_length);
        if main_len == 0 {
            return 0;
        }
        let main_off = self.main_offset(raw_offset.min(raw_length));
        ((u128::from(main_off) * 10_000) / u128::from(main_len)).min(10_000) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_gives_raw_numbers() {
        let hidden = Hidden::default();
        assert!(hidden.is_empty());
        assert_eq!(hidden.main_offset(0), 0);
        assert_eq!(hidden.main_offset(350), 350);
        assert_eq!(hidden.main_length(1_000), 1_000);
        assert_eq!(hidden.main_progress(350, 1_000), 3_500);
        assert_eq!(hidden.main_progress(1_000, 1_000), 10_000);
        assert_eq!(hidden.main_progress(0, 0), 0);
    }

    #[test]
    fn nested_overlapping_and_adjacent_ranges_merge() {
        let hidden = Hidden::new([
            (100, 200),
            (120, 180), // nested
            (200, 250), // adjacent
            (240, 300), // overlapping
            (50, 50),   // empty, ignored
            (500, 400), // inverted, ignored
            (400, 450), // separate
        ]);
        assert_eq!(hidden.ranges(), &[(100, 300), (400, 450)]);
        assert_eq!(hidden.main_length(1_000), 750);
    }

    #[test]
    fn main_offset_before_inside_and_after_ranges() {
        let hidden = Hidden::new([(100, 200), (400, 500)]);
        // Before first range.
        assert_eq!(hidden.main_offset(0), 0);
        assert_eq!(hidden.main_offset(99), 99);
        // At start of and inside first range -> start of range (100).
        assert_eq!(hidden.main_offset(100), 100);
        assert_eq!(hidden.main_offset(150), 100);
        assert_eq!(hidden.main_offset(199), 100);
        // Right after first range and between ranges.
        assert_eq!(hidden.main_offset(200), 100);
        assert_eq!(hidden.main_offset(300), 200);
        // Inside second range -> 400 - 100 = 300.
        assert_eq!(hidden.main_offset(400), 300);
        assert_eq!(hidden.main_offset(450), 300);
        // After second range.
        assert_eq!(hidden.main_offset(500), 300);
        assert_eq!(hidden.main_offset(1_000), 800);

        assert_eq!(hidden.main_length(1_000), 800);
        assert_eq!(hidden.main_progress(0, 1_000), 0);
        assert_eq!(hidden.main_progress(150, 1_000), 1_250);
        assert_eq!(hidden.main_progress(300, 1_000), 2_500);
        assert_eq!(hidden.main_progress(450, 1_000), 3_750);
        assert_eq!(hidden.main_progress(1_000, 1_000), 10_000);
    }
}
