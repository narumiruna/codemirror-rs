use std::{
    cell::Cell,
    fmt,
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use super::{Deadline, DiffChange, DiffConfig, Input, presentable};
use crate::EditError;

// One JS module instance per editor thread. An override reads the last
// built-in search flag *after* its callback, which may itself run a diff.
thread_local! {
    pub(super) static LAST_PRECISE: Cell<bool> = const { Cell::new(true) };
}

/// Lossless search settings for standalone calls, session builds and edit windows.
/// An override bypasses both limits, even for equal input. Ranges are relative
/// to the supplied slices. An override may omit any mismatch, even all of
/// them. Reject out-of-bounds, reversed or unordered ranges. Chunk precision
/// inherits the last built-in lossless search's coarse-match flag on this thread.
#[derive(Clone, Debug)]
pub struct Utf16DiffPolicy {
    pub search: DiffConfig,
    pub timeout: Duration,
    pub diff_override: Option<Utf16DiffOverride>,
}

/// An explicit JS diff configuration with no scanLimit uses 1e9. Omitting
/// the entire editor configuration instead uses DiffConfig::default() (500).
impl Default for Utf16DiffPolicy {
    fn default() -> Self {
        Self {
            search: DiffConfig::STANDALONE,
            timeout: Duration::ZERO,
            diff_override: None,
        }
    }
}

type Override = dyn Fn(&[u16], &[u16]) -> Vec<Utf16DiffChange> + Send + Sync;
#[derive(Clone)]
pub struct Utf16DiffOverride(Arc<Override>);

impl Utf16DiffOverride {
    pub fn new(f: impl Fn(&[u16], &[u16]) -> Vec<Utf16DiffChange> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }
}
impl fmt::Debug for Utf16DiffOverride {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Utf16DiffOverride").finish_non_exhaustive()
    }
}
impl From<DiffConfig> for Utf16DiffPolicy {
    fn from(search: DiffConfig) -> Self {
        Self {
            search,
            ..Default::default()
        }
    }
}
impl Utf16DiffPolicy {
    pub(in crate::merge) fn with_stock_options<T>(
        &self,
        run: impl FnOnce(&super::raw::DiffOptions<'_>) -> T,
    ) -> T {
        let callback = self.diff_override.as_ref().map(|f| {
            move |a: &[u16], b: &[u16]| {
                (f.0)(a, b)
                    .into_iter()
                    .map(|c| {
                        let [fa, ta, fb, tb] = [c.a.start, c.a.end, c.b.start, c.b.end]
                            .map(|p| i64::try_from(p).unwrap_or(i64::MAX));
                        super::raw::Change::new(fa, ta, fb, tb)
                    })
                    .collect()
            }
        });
        run(&super::raw::DiffOptions {
            search: self.search,
            timeout: self.timeout,
            diff_override: callback.as_ref().map(|f| f as _),
        })
    }
    pub fn diff(&self, a: &[u16], b: &[u16]) -> Result<Utf16Diff, EditError> {
        self.compute(a, b, false)
    }
    pub fn presentable_diff(&self, a: &[u16], b: &[u16]) -> Result<Utf16Diff, EditError> {
        self.compute(a, b, true)
    }
    fn compute(&self, a: &[u16], b: &[u16], display: bool) -> Result<Utf16Diff, EditError> {
        let Some(callback) = &self.diff_override else {
            let deadline = Deadline::new(self.timeout, &Instant::now);
            let mut diff = self.search.compute_utf16(a, b, display, deadline.as_ref());
            diff.precise = LAST_PRECISE.get();
            return Ok(diff);
        };
        let mut changes: Vec<_> = (callback.0)(a, b)
            .into_iter()
            .map(|c| DiffChange { a: c.a, b: c.b })
            .collect();
        let valid = |changes: &[DiffChange]| {
            changes
                .iter()
                .all(|c| a.get(c.a.clone()).is_some() && b.get(c.b.clone()).is_some())
                && changes
                    .windows(2)
                    .all(|w| w[0].a.end <= w[1].a.start && w[0].b.end <= w[1].b.start)
        };
        if !valid(&changes) {
            return Err(EditError::InvalidRange);
        }
        if display {
            presentable::checked_presentable(&mut changes, &UnitInput(a), &UnitInput(b))
                .ok_or(EditError::InvalidRange)?;
            if !valid(&changes) {
                return Err(EditError::InvalidRange);
            }
        }
        Ok(Utf16Diff {
            changes: changes
                .into_iter()
                .map(|c| Utf16DiffChange { a: c.a, b: c.b })
                .collect(),
            precise: LAST_PRECISE.get(),
        })
    }
}

/// A pair of changed ranges in UTF-16 code units. An empty range in A marks
/// an insertion. An empty range in B marks a deletion. Two empty ranges can
/// mark a boundary used to group display ranges. An endpoint can lie within
/// a surrogate pair, for example when a lone surrogate matches part of a pair.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16DiffChange {
    pub a: Range<usize>,
    pub b: Range<usize>,
}

/// Ordered, non-overlapping changes. Built-in searches preserve equal gaps;
/// a custom override need not report every mismatch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16Diff {
    pub changes: Vec<Utf16DiffChange>,
    /// False if a search limit, the work budget, a timeout, or range
    /// validation required a coarser diff. True does not guarantee the
    /// smallest possible edit script.
    pub precise: bool,
}

/// Diff two UTF-16 slices with the default limits. All units are literal,
/// including lone surrogates, CR, and LF. No line-ending conversion occurs.
/// Search trims in code units, including at a split surrogate pair. Raw
/// normalization preserves a zero-width edit if a later trim makes it
/// adjacent to another edit. Native work limits and validation can still
/// select different ranges from the upstream diff.
pub fn diff_utf16(a: &[u16], b: &[u16]) -> Utf16Diff {
    DiffConfig::STANDALONE.diff_utf16(a, b)
}

/// Diff two UTF-16 slices and align changes to words and lines for display.
/// The same input and offset rules apply as for [`diff_utf16`].
pub fn presentable_diff_utf16(a: &[u16], b: &[u16]) -> Utf16Diff {
    DiffConfig::STANDALONE.presentable_diff_utf16(a, b)
}

impl DiffConfig {
    /// Diff literal UTF-16 slices with this scan limit.
    pub fn diff_utf16(self, a: &[u16], b: &[u16]) -> Utf16Diff {
        self.diff_utf16_with_timeout(a, b, Duration::ZERO)
    }

    /// Diff literal UTF-16 slices for display with this scan limit.
    pub fn presentable_diff_utf16(self, a: &[u16], b: &[u16]) -> Utf16Diff {
        self.presentable_diff_utf16_with_timeout(a, b, Duration::ZERO)
    }

    /// Diff UTF-16 slices with the advisory limit of [`Self::diff_with_timeout`].
    pub fn diff_utf16_with_timeout(self, a: &[u16], b: &[u16], timeout: Duration) -> Utf16Diff {
        let deadline = Deadline::new(timeout, &Instant::now);
        self.compute_utf16(a, b, false, deadline.as_ref())
    }

    /// Diff UTF-16 slices for display with the limit of [`Self::diff_with_timeout`].
    pub fn presentable_diff_utf16_with_timeout(
        self,
        a: &[u16],
        b: &[u16],
        timeout: Duration,
    ) -> Utf16Diff {
        let deadline = Deadline::new(timeout, &Instant::now);
        self.compute_utf16(a, b, true, deadline.as_ref())
    }

    fn compute_utf16(
        self,
        a: &[u16],
        b: &[u16],
        display: bool,
        deadline: Option<&Deadline<'_>>,
    ) -> Utf16Diff {
        LAST_PRECISE.set(true);
        if a == b {
            return Utf16Diff {
                changes: Vec::new(),
                precise: true,
            };
        }
        let result = self.compute_inputs(&UnitInput(a), &UnitInput(b), display, deadline);
        Utf16Diff {
            changes: result
                .changes
                .into_iter()
                .map(|ch| Utf16DiffChange { a: ch.a, b: ch.b })
                .collect(),
            precise: result.precise,
        }
    }
}

pub(super) struct UnitInput<'a>(pub(super) &'a [u16]);

impl Input for UnitInput<'_> {
    type Symbol = u16;
    const LF: u16 = b'\n' as u16;
    const SPLIT_PAIRS: bool = true;

    fn symbols(&self) -> &[u16] {
        self.0
    }

    fn boundary(&self, unit: usize) -> Result<usize, (usize, usize)> {
        if self.is_trim_boundary(unit) {
            Ok(unit)
        } else {
            Err((unit - 1, unit + 1))
        }
    }

    fn is_trim_boundary(&self, unit: usize) -> bool {
        unit == 0 || unit == self.0.len() || !high(self.0[unit - 1]) || !low(self.0[unit])
    }

    fn units(&self, range: Range<usize>) -> &[u16] {
        &self.0[range]
    }

    fn search_bytes(&self, range: Range<usize>) -> usize {
        range.len() * size_of::<u16>()
    }

    fn find(&self, range: Range<usize>, needle: &Self, pattern: Range<usize>) -> Option<usize> {
        let start = range.start;
        find_units(&self.0[range], &needle.0[pattern]).map(|offset| start + offset)
    }

    fn word_before(&self, index: usize) -> usize {
        if index >= 2 && low(self.0[index - 1]) {
            word_pair(&self.0[index - 2..index])
        } else {
            index.checked_sub(1).map_or(0, |i| unit_word(self.0[i]))
        }
    }

    fn word_after(&self, index: usize) -> usize {
        let Some(&unit) = self.0.get(index) else {
            return 0;
        };
        if index + 1 < self.0.len() && high(unit) {
            word_pair(&self.0[index..index + 2])
        } else {
            unit_word(unit)
        }
    }
}

fn high(unit: u16) -> bool {
    (0xd800..=0xdbff).contains(&unit)
}

fn low(unit: u16) -> bool {
    (0xdc00..=0xdfff).contains(&unit)
}

fn unit_word(unit: u16) -> usize {
    usize::from(char::from_u32(unit.into()).is_some_and(presentable::word))
}

fn word_pair(units: &[u16]) -> usize {
    // The pinned word regex tests a two-unit slice if it sees a leading
    // high surrogate or trailing low surrogate, even if it is unpaired.
    if char::decode_utf16(units.iter().copied()).any(|ch| ch.is_ok_and(char::is_alphanumeric)) {
        2
    } else {
        0
    }
}

fn find_units(text: &[u16], needle: &[u16]) -> Option<usize> {
    match needle {
        [] => return Some(0),
        &[unit] => return text.iter().position(|&u| u == unit),
        _ if needle.len() > text.len() => return None,
        _ => (),
    }
    // Knuth-Morris-Pratt: each charged search does linear work even when
    // the text has many partial matches of a long, repeated seed.
    let mut prefix = vec![0; needle.len()];
    for i in 1..needle.len() {
        prefix[i] = advance(needle, &prefix, prefix[i - 1], needle[i]);
    }
    let mut matched = 0;
    for (i, &unit) in text.iter().enumerate() {
        matched = advance(needle, &prefix, matched, unit);
        if matched == needle.len() {
            return Some(i + 1 - matched);
        }
    }
    None
}

fn advance(needle: &[u16], prefix: &[usize], mut matched: usize, unit: u16) -> usize {
    while matched != 0 && needle[matched] != unit {
        matched = prefix[matched - 1];
    }
    matched + usize::from(needle[matched] == unit)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::merge::diff::{Budget, find_diff};

    const A: &[u16] = &[0xd800, b'a' as u16, b'b' as u16, 13, 10, 0xdc00];
    const B: &[u16] = &[0xd800, b'b' as u16, b'a' as u16, 13, 10, 0xdc00];

    #[test]
    fn expired_deadline_uses_the_native_fallback() {
        let epoch = Instant::now();
        for display in [false, true] {
            let reads = Cell::new(0);
            let now = || {
                let read = reads.get();
                reads.set(read + 1);
                epoch + Duration::from_millis(2 * read)
            };
            let deadline = Deadline::new(Duration::from_millis(1), &now);
            let diff = DiffConfig::default().compute_utf16(A, B, display, deadline.as_ref());
            assert_eq!(reads.get(), 2);
            assert!(!diff.precise);
            assert_eq!(diff.changes, [Utf16DiffChange { a: 1..3, b: 1..3 }]);
        }
    }

    #[test]
    fn exhausted_budget_uses_the_same_native_fallback() {
        let diff = find_diff(
            &UnitInput(A),
            &UnitInput(B),
            250,
            &mut Budget::Limited(0),
            None,
        );
        assert!(!diff.precise);
        assert_eq!(diff.changes[0].a, 1..3);
        assert_eq!(diff.changes[0].b, 1..3);
    }
}
