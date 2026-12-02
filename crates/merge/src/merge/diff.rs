use std::{
    cell::OnceCell,
    fmt,
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{Text, line_projection::NormalizedInput};

#[path = "presentable.rs"]
mod presentable;
#[cfg(test)]
mod timeout_tests;

/// A matching pair of changed ranges in UTF-8 bytes. An insertion has an empty
/// range in A, and a deletion has an empty range in B. A trimmed split can be
/// empty on both sides and still affect how display ranges join.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffChange {
    pub a: Range<usize>,
    pub b: Range<usize>,
}

/// Ordered, non-overlapping changes. The gaps have identical content on both sides.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diff {
    pub changes: Vec<DiffChange>,
    /// False if the search limit, work budget, or timeout required a coarser diff.
    /// True does not guarantee the smallest possible edit script.
    pub precise: bool,
}

/// Limits for the native diff. Search uses UTF-16 coordinates for upstream
/// alignment and returns UTF-8 byte ranges. When the timeout is disabled, a
/// capped scalar probe can align nearby revisions before the seed search.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiffConfig {
    /// Number of changed characters to search per unmatched region before using
    /// a coarser search. Chunk diff size cutoffs count each recorded CRLF
    /// separator as one UTF-16 unit, including for the 300-unit minimum for
    /// coarse matches. Content CRLF counts as two units. The default is 500.
    pub scan_limit: usize,
}

impl Default for DiffConfig {
    fn default() -> Self {
        Self { scan_limit: 500 }
    }
}

/// Compute a diff with the default limits.
pub fn diff(a: &str, b: &str) -> Diff {
    DiffConfig::default().diff(a, b)
}

/// Compute a diff and align changes to words and lines for display.
/// A shift to a word boundary does not increase the context available for
/// a subsequent line shift of the same insertion or deletion.
pub fn presentable_diff(a: &str, b: &str) -> Diff {
    DiffConfig::default().presentable_diff(a, b)
}

enum DiffMode<'a> {
    Raw(&'a str, &'a str),
    Display(&'a str, &'a str),
    ChunkDisplay(&'a Text, &'a Text),
}

impl<'a> DiffMode<'a> {
    fn inputs(&self) -> [(&'a str, Option<&'a Text>); 2] {
        match *self {
            Self::Raw(a, b) | Self::Display(a, b) => [(a, None), (b, None)],
            Self::ChunkDisplay(a, b) => [(a.as_str(), Some(a)), (b.as_str(), Some(b))],
        }
    }
}

impl DiffConfig {
    pub fn diff(self, a: &str, b: &str) -> Diff {
        self.diff_with_timeout(a, b, Duration::ZERO)
    }

    pub fn presentable_diff(self, a: &str, b: &str) -> Diff {
        self.presentable_diff_with_timeout(a, b, Duration::ZERO)
    }

    /// Compute a diff with an optional elapsed time limit. Zero disables it.
    /// The main search checks the limit periodically and can use a coarser diff
    /// after it expires. A nonzero limit skips the untimed shortcut for large
    /// nearby revisions. This does not set a maximum run time.
    pub fn diff_with_timeout(self, a: &str, b: &str, timeout: Duration) -> Diff {
        self.compute(DiffMode::Raw(a, b), timeout, &Instant::now)
    }

    /// Compute a display diff with the same limit as [`Self::diff_with_timeout`].
    pub fn presentable_diff_with_timeout(self, a: &str, b: &str, timeout: Duration) -> Diff {
        self.compute(DiffMode::Display(a, b), timeout, &Instant::now)
    }

    pub(super) fn presentable_chunk_diff(self, a: &Text, b: &Text, timeout: Duration) -> Diff {
        const MAX_PROJECTED_BYTES: usize = 512;
        let deadline = Deadline::new(timeout, &Instant::now);
        let (raw_a, raw_b) = (a.as_str(), b.as_str());
        if a.len().max(b.len()) <= MAX_PROJECTED_BYTES
            && raw_a != raw_b
            && (raw_a.contains("\r\n") || raw_b.contains("\r\n"))
        {
            let [a, b] = [a, b].map(|text| NormalizedInput::for_text(text, false));
            if a.text.len() < raw_a.len() || b.text.len() < raw_b.len() {
                let mut diff = self
                    .compute_with_deadline(DiffMode::Display(&a.text, &b.text), deadline.as_ref());
                for change in &mut diff.changes {
                    change.a = a.original_byte(change.a.start)..a.original_byte(change.a.end);
                    change.b = b.original_byte(change.b.start)..b.original_byte(change.b.end);
                }
                // A logical match between LF and CRLF can hide an original-byte
                // edit. Use the raw search if any unchanged gap differs in bytes.
                if equal_gaps(raw_a, raw_b, &diff.changes) {
                    return diff;
                }
            }
        }
        self.compute_with_deadline(DiffMode::ChunkDisplay(a, b), deadline.as_ref())
    }

    fn compute(self, mode: DiffMode<'_>, timeout: Duration, now: &dyn Fn() -> Instant) -> Diff {
        let deadline = Deadline::new(timeout, now);
        self.compute_with_deadline(mode, deadline.as_ref())
    }

    fn compute_with_deadline(self, mode: DiffMode<'_>, deadline: Option<&Deadline<'_>>) -> Diff {
        let [(a, doc_a), (b, doc_b)] = mode.inputs();
        if a == b {
            return Diff {
                changes: Vec::new(),
                precise: true,
            };
        }
        let (a, b) = (Input::new(a, doc_a), Input::new(b, doc_b));
        let depth = self.scan_limit / 2;
        let mut budget = Budget(
            (a.len() + b.len())
                .saturating_mul(16)
                .saturating_add(depth.min(1024).pow(2) * 4),
        );
        let mut result = find_diff(&a, &b, depth, &mut budget, deadline);
        normalize(&mut result.changes, &a, &b);
        if !matches!(mode, DiffMode::Raw(..)) {
            presentable::make_presentable(&mut result.changes, &a, &b);
        }
        to_byte_ranges(&mut result.changes, &a, &b);
        result
    }
}

fn equal_gaps(a: &str, b: &str, changes: &[DiffChange]) -> bool {
    let (mut end_a, mut end_b) = (0, 0);
    for change in changes {
        if a[end_a..change.a.start] != b[end_b..change.b.start] {
            return false;
        }
        (end_a, end_b) = (change.a.end, change.b.end);
    }
    a[end_a..] == b[end_b..]
}

/// A custom diff that bypasses the native search and its limits.
///
/// The callback receives A then B, including when the inputs are equal. It
/// returns ordered ranges in UTF-8 bytes, relative to those inputs. The text
/// before, between, and after the ranges must match exactly on both sides.
#[derive(Clone)]
pub struct DiffOverride(Arc<OverrideFn>);

type OverrideFn = dyn Fn(&str, &str) -> Vec<DiffChange> + Send + Sync;

impl fmt::Debug for DiffOverride {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiffOverride").finish_non_exhaustive()
    }
}

/// The callback returned invalid UTF-8 ranges, overlapping or unordered
/// changes, or unequal text outside the changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidDiffOverride;

impl fmt::Display for InvalidDiffOverride {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid diff override: expected ordered UTF-8 ranges separated by equal text")
    }
}

impl std::error::Error for InvalidDiffOverride {}

impl DiffOverride {
    pub fn new(callback: impl Fn(&str, &str) -> Vec<DiffChange> + Send + Sync + 'static) -> Self {
        Self(Arc::new(callback))
    }

    /// Return the checked ranges without trimming, shifting, or joining them.
    /// A valid override is marked precise; it need not return a minimal diff.
    pub fn diff(&self, a: &str, b: &str) -> Result<Diff, InvalidDiffOverride> {
        let changes = (self.0)(a, b);
        let (mut end_a, mut end_b) = (0, 0);
        for change in &changes {
            if change.a.start < end_a
                || change.b.start < end_b
                || a.get(change.a.clone()).is_none()
                || b.get(change.b.clone()).is_none()
                || a[end_a..change.a.start] != b[end_b..change.b.start]
            {
                return Err(InvalidDiffOverride);
            }
            (end_a, end_b) = (change.a.end, change.b.end);
        }
        if a[end_a..] != b[end_b..] {
            return Err(InvalidDiffOverride);
        }
        Ok(Diff {
            changes,
            precise: true,
        })
    }

    /// Check the ranges, then apply display normalization only. This skips
    /// the raw normalization that follows the native search.
    pub fn presentable_diff(&self, a: &str, b: &str) -> Result<Diff, InvalidDiffOverride> {
        self.display_diff(DiffMode::Display(a, b))
    }

    pub(super) fn presentable_chunk_diff(
        &self,
        a: &Text,
        b: &Text,
    ) -> Result<Diff, InvalidDiffOverride> {
        self.display_diff(DiffMode::ChunkDisplay(a, b))
    }

    fn display_diff(&self, mode: DiffMode<'_>) -> Result<Diff, InvalidDiffOverride> {
        let [(a, doc_a), (b, doc_b)] = mode.inputs();
        let mut result = self.diff(a, b)?;
        if !result.changes.is_empty() {
            let (a, b) = (Input::new(a, doc_a), Input::new(b, doc_b));
            for change in &mut result.changes {
                change.a = a.char_index(change.a.start)..a.char_index(change.a.end);
                change.b = b.char_index(change.b.start)..b.char_index(change.b.end);
            }
            presentable::make_presentable(&mut result.changes, &a, &b);
            to_byte_ranges(&mut result.changes, &a, &b);
        }
        Ok(result)
    }
}

fn to_byte_ranges(changes: &mut [DiffChange], a: &Input<'_>, b: &Input<'_>) {
    for change in changes {
        change.a = a.bytes(change.a.clone());
        change.b = b.bytes(change.b.clone());
    }
}

struct Input<'a> {
    text: &'a str,
    chars: Vec<char>,
    offsets: Vec<usize>,
    // Each supplementary scalar introduces one extra UTF-16 code unit.
    supplementary: Vec<(usize, usize)>,
    // Scalar indices of the LF in each recorded CRLF, for chunk diffs only.
    crlfs: Vec<usize>,
    utf16: OnceCell<Vec<u16>>,
}

impl<'a> Input<'a> {
    fn new(text: &'a str, doc: Option<&Text>) -> Self {
        let mut supplementary = Vec::new();
        let mut crlfs = Vec::new();
        let all_pairs_are_breaks = doc.is_some_and(|doc| !doc.has_explicit_lines());
        let (chars, mut offsets): (Vec<_>, Vec<_>) = text
            .char_indices()
            .enumerate()
            .map(|(index, (byte, ch))| {
                if ch.len_utf16() == 2 {
                    supplementary.push((index, index + supplementary.len()));
                } else if ch == '\n'
                    && byte != 0
                    && text.as_bytes()[byte - 1] == b'\r'
                    && (all_pairs_are_breaks || doc.is_some_and(|doc| doc.splits_raw_crlf(byte)))
                {
                    crlfs.push(index);
                }
                (ch, byte)
            })
            .unzip();
        offsets.push(text.len());
        Self {
            text,
            chars,
            offsets,
            supplementary,
            crlfs,
            utf16: OnceCell::new(),
        }
    }

    fn len(&self) -> usize {
        self.chars.len()
    }

    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        self.offsets[range.start]..self.offsets[range.end]
    }

    fn slice(&self, range: Range<usize>) -> &str {
        &self.text[self.bytes(range)]
    }

    fn utf16_at(&self, index: usize) -> usize {
        index + self.supplementary.partition_point(|&(i, _)| i < index)
    }

    fn logical_size(&self, range: Range<usize>) -> usize {
        let units = self.utf16_at(range.end) - self.utf16_at(range.start);
        self.scan_size(&range, units)
    }

    // Only count a CRLF as one unit if both of its characters are in the window.
    fn scan_size(&self, range: &Range<usize>, utf16_len: usize) -> usize {
        let first = self.crlfs.partition_point(|&lf| lf <= range.start);
        let breaks = self.crlfs[first..].partition_point(|&lf| lf < range.end);
        utf16_len - breaks
    }

    // Return the scalar index, or the next boundary if the unit splits a pair.
    fn scalar_boundary(&self, unit: usize) -> Result<usize, usize> {
        let extra = self
            .supplementary
            .partition_point(|&(_, start)| start < unit);
        let index = unit - extra;
        if extra > 0 && self.supplementary[extra - 1].1 + 1 == unit {
            Err(index + 1)
        } else {
            Ok(index)
        }
    }

    fn units(&self, range: Range<usize>) -> &[u16] {
        &self
            .utf16
            .get_or_init(|| self.text.encode_utf16().collect())[range]
    }

    fn char_index(&self, offset: usize) -> usize {
        self.offsets.binary_search(&offset).unwrap()
    }
}

struct Deadline<'a> {
    start: Instant,
    timeout: Duration,
    now: &'a dyn Fn() -> Instant,
}

impl<'a> Deadline<'a> {
    fn new(timeout: Duration, now: &'a dyn Fn() -> Instant) -> Option<Self> {
        (!timeout.is_zero()).then(|| Self {
            start: now(),
            timeout,
            now,
        })
    }

    fn expired(&self) -> bool {
        (self.now)().saturating_duration_since(self.start) > self.timeout
    }
}

struct Budget(usize);

impl Budget {
    fn spend(&mut self, amount: usize) -> bool {
        let permitted = amount <= self.0;
        self.0 = self.0.saturating_sub(amount);
        permitted
    }
}

fn common_prefix(a: &Input<'_>, ra: Range<usize>, b: &Input<'_>, rb: Range<usize>) -> usize {
    // The pinned diff skips this prefix when the absolute UTF-16 offsets
    // on the two sides compare equal. Range alignment depends on this guard.
    if a.utf16_at(ra.start) == b.utf16_at(rb.end) {
        return 0;
    }
    a.chars[ra]
        .iter()
        .zip(&b.chars[rb])
        .take_while(|(a, b)| a == b)
        .count()
}

fn common_suffix(a: &[char], b: &[char]) -> usize {
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(a, b)| a == b)
        .count()
}

fn trim(change: &mut DiffChange, a: &Input<'_>, b: &Input<'_>) {
    let prefix = common_prefix(a, change.a.clone(), b, change.b.clone());
    change.a.start += prefix;
    change.b.start += prefix;
    let suffix = common_suffix(&a.chars[change.a.clone()], &b.chars[change.b.clone()]);
    change.a.end -= suffix;
    change.b.end -= suffix;
}

fn find_diff(
    a: &Input<'_>,
    b: &Input<'_>,
    depth: usize,
    budget: &mut Budget,
    deadline: Option<&Deadline<'_>>,
) -> Diff {
    let mut result = Diff {
        changes: Vec::new(),
        precise: true,
    };
    let mut pending = vec![DiffChange {
        a: 0..a.len(),
        b: 0..b.len(),
    }];
    let mut frontiers = [Frontier::default(), Frontier::default()];
    while let Some(mut change) = pending.pop() {
        trim(&mut change, a, b);
        let units_a = a.utf16_at(change.a.start)..a.utf16_at(change.a.end);
        let units_b = b.utf16_at(change.b.start)..b.utf16_at(change.b.end);
        let (len_a, len_b) = (units_a.len(), units_b.len());
        if len_a == 0 || len_b == 0 {
            result.changes.push(change);
            continue;
        }

        let shared = if len_a > len_b {
            contained(a, &change.a, b, &change.b, budget)
                .map(|start| (start, change.b.start, change.b.len()))
        } else if len_b > len_a {
            contained(b, &change.b, a, &change.a, budget)
                .map(|start| (change.a.start, start, change.a.len()))
        } else {
            None
        };
        let split = shared.or_else(|| {
            if len_a == 1 || len_b == 1 {
                return None;
            }
            let smaller_units = len_a.min(len_b);
            let size_limit = depth.saturating_mul(16);
            let scan_size = || {
                a.scan_size(&change.a, len_a)
                    .min(b.scan_size(&change.b, len_b))
            };
            let over_size_limit = smaller_units > size_limit && scan_size() > size_limit;
            if deadline.is_none() && !over_size_limit && smaller_units > 512 {
                // In a large window, a short probe keeps nearby edits together
                // instead of anchoring to a distant copy of a repeated seed.
                // A timed diff must try seeds and check its deadline before
                // using Myers, rather than split this region with the probe.
                let limit = (len_a + len_b).saturating_mul(4).min(budget.0 / 2);
                let mut probe = Budget(limit);
                let split = snake(
                    &a.chars[change.a.clone()],
                    &b.chars[change.b.clone()],
                    &mut frontiers,
                    depth.min(16),
                    &mut probe,
                    None,
                );
                budget.spend(limit - probe.0);
                if let Search::Split(x, y) = split {
                    return Some((change.a.start + x, change.b.start + y, 0));
                }
            }
            if let Some(anchor) = find_match(a, b, &change, MatchMode::Half, budget) {
                return Some(anchor);
            }
            let search = if over_size_limit {
                Search::Limit
            } else if len_a != change.a.len() || len_b != change.b.len() {
                let start_a = units_a.start;
                let start_b = units_b.start;
                match snake(
                    a.units(units_a),
                    b.units(units_b),
                    &mut frontiers,
                    depth,
                    budget,
                    deadline,
                ) {
                    Search::Split(x, y) => match (
                        split_scalar(a, start_a + x, &change.a),
                        split_scalar(b, start_b + y, &change.b),
                    ) {
                        (Some(x), Some(y)) => Search::Split(x, y),
                        _ => Search::NoMatch,
                    },
                    result => result,
                }
            } else {
                snake(
                    &a.chars[change.a.clone()],
                    &b.chars[change.b.clone()],
                    &mut frontiers,
                    depth,
                    budget,
                    deadline,
                )
            };
            match search {
                Search::Split(x, y) => Some((change.a.start + x, change.b.start + y, 0)),
                Search::NoMatch => None,
                Search::Limit => {
                    result.precise = false;
                    const MIN_SEED: usize = 50;
                    let scan_size = scan_size();
                    if (over_size_limit && scan_size > depth.saturating_mul(64))
                        || scan_size / 6 < MIN_SEED
                    {
                        return None;
                    }
                    // Keep seed matching in the original string coordinates.
                    // Only eligibility for the coarse search uses logical size.
                    let mut size = smaller_units / 6;
                    while size >= MIN_SEED && budget.0 > 0 {
                        if let Some(shared) =
                            find_match(a, b, &change, MatchMode::Coarse(size), budget)
                        {
                            return Some(shared);
                        }
                        size /= 2;
                    }
                    None
                }
            }
        });
        if let Some((x, y, len)) = split
            && (x, y) != (change.a.end, change.b.end)
            && (x + len, y + len) != (change.a.start, change.b.start)
        {
            pending.push(DiffChange {
                a: x + len..change.a.end,
                b: y + len..change.b.end,
            });
            pending.push(DiffChange {
                a: change.a.start..x,
                b: change.b.start..y,
            });
        } else {
            result.changes.push(change);
        }
    }
    result
}

fn contained(
    long: &Input<'_>,
    outer: &Range<usize>,
    short: &Input<'_>,
    inner: &Range<usize>,
    budget: &mut Budget,
) -> Option<usize> {
    let text = long.slice(outer.clone());
    // The one-character search is terminal. Its follow-up ranges have an
    // empty side, so those bytes will not be searched again.
    if inner.len() != 1 && !budget.spend(1 + text.len() / 32) {
        return None;
    }
    let offset = text.find(short.slice(inner.clone()))?;
    Some(long.char_index(long.offsets[outer.start] + offset))
}

enum MatchMode {
    Half,
    Coarse(usize),
}

// Test evenly spaced seeds from the longer range. Extend hits in both directions.
fn find_match(
    a: &Input<'_>,
    b: &Input<'_>,
    change: &DiffChange,
    mode: MatchMode,
    budget: &mut Budget,
) -> Option<(usize, usize, usize)> {
    let len_a = a.utf16_at(change.a.end) - a.utf16_at(change.a.start);
    let len_b = b.utf16_at(change.b.end) - b.utf16_at(change.b.start);
    let (long, short, outer, inner, swap) = if len_a >= len_b {
        (a, b, &change.a, &change.b, false)
    } else {
        (b, a, &change.b, &change.a, true)
    };
    let long_len = len_a.max(len_b);
    let size = match mode {
        MatchMode::Half if long_len >= 4 && len_a.min(len_b) >= long_len.div_ceil(2) => {
            long_len / 4
        }
        MatchMode::Half => return None,
        MatchMode::Coarse(size) => size,
    };
    // Repeated seeds can match at many positions. Limit their work here so
    // the general search still has budget if the seeds do not help.
    let mut allowance = Budget(
        (outer.len() + inner.len())
            .saturating_mul(4)
            .min(budget.0 / 2),
    );
    let mut spend = |cost| allowance.spend(cost) && budget.spend(cost);
    let mut best = None;
    let mut best_len = 0;
    let mut cursor = long.utf16_at(outer.start) + size;
    let limit = long.utf16_at(outer.end);
    while cursor < limit {
        let start = long.scalar_boundary(cursor).unwrap_or_else(|next| next);
        let to = long.utf16_at(start) + size;
        if to >= limit {
            break;
        }
        let end = long.scalar_boundary(to).unwrap_or_else(|next| {
            // A one-unit seed must not disappear when it starts a pair.
            if size == 1 { next } else { next - 1 }
        });
        if end == outer.end {
            break;
        }
        cursor = long.utf16_at(end);
        let range = start..end;
        let seed = long.slice(start..end);
        let mut from = inner.start;
        while from + range.len() <= inner.end {
            // Reserve the cost of this substring search before scanning. Charge
            // for seed bytes too, so overlapping hits cannot cause unbounded work.
            let text = short.slice(from..inner.end);
            if !spend(1 + (text.len() + seed.len()) / 32) {
                return best;
            }
            let Some(offset) = text.find(seed) else {
                break;
            };
            let hit = short.char_index(short.offsets[from] + offset);
            let suffix = common_suffix(
                &long.chars[outer.start..start],
                &short.chars[inner.start..hit],
            );
            let prefix = common_prefix(long, end..outer.end, short, hit + range.len()..inner.end);
            let (x, y, len) = (start - suffix, hit - suffix, range.len() + prefix + suffix);
            let match_len = long.utf16_at(x + len) - long.utf16_at(x);
            if match_len > best_len {
                best_len = match_len;
                best = Some(if swap { (y, x, len) } else { (x, y, len) });
            }
            if !spend(1 + prefix + suffix) {
                return best;
            }
            from = hit + 1;
        }
    }
    best
}

fn split_scalar(input: &Input<'_>, unit: usize, range: &Range<usize>) -> Option<usize> {
    match input.scalar_boundary(unit) {
        Ok(index) => Some(index - range.start),
        // The pinned bisection advances over the pair unless that ends the region.
        Err(next) => (next < range.end).then_some(next - range.start),
    }
}

#[derive(Default)]
struct Frontier {
    reach: Vec<isize>,
    start: isize,
    end: isize,
}

enum Search {
    Split(usize, usize),
    NoMatch,
    Limit,
}

// Myers' bidirectional search. Only keep diagonals within the allowed depth.
fn snake<T: Eq>(
    a: &[T],
    b: &[T],
    frontiers: &mut [Frontier; 2],
    depth: usize,
    budget: &mut Budget,
    deadline: Option<&Deadline<'_>>,
) -> Search {
    if deadline.is_some_and(Deadline::expired) {
        return Search::Limit;
    }
    let max = (a.len() + b.len()).div_ceil(2) - 1;
    let depth = depth.min(max).min(budget.0.isqrt());
    let [forward, backward] = frontiers;
    for frontier in [&mut *forward, &mut *backward] {
        frontier.reset(depth);
    }
    let odd = !a.len().abs_diff(b.len()).is_multiple_of(2);
    for d in 0..=depth as isize {
        if d % 64 == 0 && deadline.is_some_and(Deadline::expired) {
            return Search::Limit;
        }
        let f = forward.advance(a, b, d, false, odd.then_some(&*backward), budget);
        let result =
            f.or_else(|| backward.advance(a, b, d, true, (!odd).then_some(&*forward), budget));
        if let Some((x, y)) = result {
            return Search::Split(x, y);
        }
        if budget.0 == 0 {
            return Search::Limit;
        }
    }
    if depth == max {
        Search::NoMatch
    } else {
        Search::Limit
    }
}

impl Frontier {
    fn reset(&mut self, depth: usize) {
        self.reach.clear();
        self.reach.resize(2 * depth + 3, -1);
        self.reach[depth + 2] = 0;
        self.start = 0;
        self.end = 0;
    }

    fn advance<T: Eq>(
        &mut self,
        a: &[T],
        b: &[T],
        d: isize,
        reverse: bool,
        other: Option<&Self>,
        budget: &mut Budget,
    ) -> Option<(usize, usize)> {
        let center = (self.reach.len() / 2) as isize;
        let (len_x, len_y) = (a.len() as isize, b.len() as isize);
        let mut k = -d + self.start;
        while k <= d - self.end {
            if !budget.spend(1) {
                break;
            }
            let i = (center + k) as usize;
            let mut x = if k == -d || (k != d && self.reach[i - 1] < self.reach[i + 1]) {
                self.reach[i + 1]
            } else {
                self.reach[i - 1] + 1
            };
            let mut y = x - k;
            while (0..len_x).contains(&x) && (0..len_y).contains(&y) {
                let same = if reverse {
                    a[(len_x - x - 1) as usize] == b[(len_y - y - 1) as usize]
                } else {
                    a[x as usize] == b[y as usize]
                };
                if !same || !budget.spend(1) {
                    break;
                }
                x += 1;
                y += 1;
            }
            self.reach[i] = x;
            if x > len_x {
                self.end += 2;
            } else if y > len_y {
                self.start += 2;
            } else if let Some(other) = other {
                let k_other = len_x - len_y - k;
                if let Some(&other_x) = other.reach.get((center + k_other) as usize)
                    && other_x >= 0
                    && x + other_x >= len_x
                {
                    return Some(if reverse {
                        (other_x as usize, (other_x - k_other) as usize)
                    } else {
                        (x as usize, y as usize)
                    });
                }
            }
            k += 2;
        }
        None
    }
}

// Chunk presentation measures gaps in logical document coordinates, unlike
// presentable_diff on raw strings. Reuse the byte ranges without rewriting CRLF.
pub(super) fn join_chunk_gaps(changes: &mut Vec<DiffChange>, a: &Text, b: &Text) {
    fn short_gap(text: &Text, from: usize, to: usize) -> bool {
        if from >= to {
            return true;
        }
        // Two logical UTF-16 units occupy at most six UTF-8 bytes.
        if to - from > 6 {
            return false;
        }
        let gap = &text.as_str()[from..to];
        let separators = gap
            .match_indices("\r\n")
            .filter(|(at, _)| text.splits_raw_crlf(from + at + 1))
            .count();
        gap.encode_utf16().count() - separators <= 2
    }
    merge_adjacent(changes, |previous, next| {
        short_gap(a, previous.a.end, next.a.start) && short_gap(b, previous.b.end, next.b.start)
    });
}

fn merge_adjacent(changes: &mut Vec<DiffChange>, join: impl Fn(&DiffChange, &DiffChange) -> bool) {
    let mut keep = 0;
    for read in 0..changes.len() {
        if keep > 0 && join(&changes[keep - 1], &changes[read]) {
            changes[keep - 1].a.end = changes[read].a.end;
            changes[keep - 1].b.end = changes[read].b.end;
        } else {
            changes.swap(keep, read);
            keep += 1;
        }
    }
    changes.truncate(keep);
}

fn normalize(changes: &mut Vec<DiffChange>, a: &Input<'_>, b: &Input<'_>) {
    // Bound repeated shifts on large groups of adjacent changes.
    for _ in 0..8 {
        merge_adjacent(changes, touching);
        let mut moved = false;
        for i in 0..changes.len() {
            let prev = i.checked_sub(1).map_or(0, |i| changes[i].a.end);
            let next = changes.get(i + 1).map_or(a.len(), |ch| ch.a.start);
            let ch = &mut changes[i];
            trim(ch, a, b);
            if ch.a.is_empty() == ch.b.is_empty() {
                continue;
            }
            let (before, after) = (ch.a.start - prev, next - ch.a.end);
            if before == 0 || after == 0 {
                continue;
            }
            let changed = if ch.a.is_empty() {
                &b.chars[ch.b.clone()]
            } else {
                &a.chars[ch.a.clone()]
            };
            if changed.ends_with(&a.chars[prev..ch.a.start]) {
                shift_left(ch, before);
                moved = true;
            } else if changed.starts_with(&a.chars[ch.a.end..next]) {
                shift_right(ch, after);
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    merge_adjacent(changes, touching);
}

fn touching(previous: &DiffChange, next: &DiffChange) -> bool {
    previous.a.end >= next.a.start && previous.b.end >= next.b.start
}

fn shift_left(ch: &mut DiffChange, by: usize) {
    ch.a = ch.a.start - by..ch.a.end - by;
    ch.b = ch.b.start - by..ch.b.end - by;
}

fn shift_right(ch: &mut DiffChange, by: usize) {
    ch.a = ch.a.start + by..ch.a.end + by;
    ch.b = ch.b.start + by..ch.b.end + by;
}
