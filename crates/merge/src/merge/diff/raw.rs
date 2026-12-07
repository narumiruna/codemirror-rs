//! Integer-coordinate results of the public string functions, not editor positions.
use super::{
    Deadline, DiffConfig,
    presentable::{word_after, word_before},
    units::{LAST_PRECISE, UnitInput},
};
use std::time::{Duration, Instant};

/// Public constructor values are not sorted, clamped, or validated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub from_a: i64,
    pub to_a: i64,
    pub from_b: i64,
    pub to_b: i64,
}
impl Change {
    pub fn new(from_a: i64, to_a: i64, from_b: i64, to_b: i64) -> Self {
        Self {
            from_a,
            to_a,
            from_b,
            to_b,
        }
    }
    pub fn offset(self, a: i64, b: i64) -> Self {
        Self::new(
            self.from_a.saturating_add(a),
            self.to_a.saturating_add(a),
            self.from_b.saturating_add(b),
            self.to_b.saturating_add(b),
        )
    }
}

type Override<'a, C> = dyn Fn(&[u16], &[u16]) -> Vec<C> + 'a;
pub type DiffOptions<'a> = Options<'a, Change>;
pub struct Options<'a, C> {
    pub search: DiffConfig,
    pub timeout: Duration,
    pub diff_override: Option<&'a Override<'a, C>>,
}
impl<C> Default for Options<'_, C> {
    fn default() -> Self {
        Self {
            search: DiffConfig::STANDALONE,
            timeout: Duration::ZERO,
            diff_override: None,
        }
    }
}

pub fn diff(a: &[u16], b: &[u16], options: &DiffOptions<'_>) -> Vec<Change> {
    diff_with_clock(a, b, options, &Instant::now)
}

pub(super) fn diff_with_clock(
    a: &[u16],
    b: &[u16],
    options: &DiffOptions<'_>,
    now: &dyn Fn() -> Instant,
) -> Vec<Change> {
    if let Some(f) = options.diff_override {
        return f(a, b);
    }
    let deadline = Deadline::new(options.timeout, now);
    LAST_PRECISE.set(true);
    if a == b {
        return vec![];
    }
    // The pin uses ToInt32(scanLimit) >> 1. Negative depths take the
    // immediate replacement branch, as does a zero depth for positive spans.
    let depth = (options.search.scan_limit as i32).max(0) as usize / 2;
    let mut budget = super::Budget::Stock;
    super::normalized_search(
        &UnitInput(a),
        &UnitInput(b),
        depth,
        &mut budget,
        deadline.as_ref(),
    )
    .changes
    .into_iter()
    .map(|c| {
        Change::new(
            c.a.start as i64,
            c.a.end as i64,
            c.b.start as i64,
            c.b.end as i64,
        )
    })
    .collect()
}

pub(in crate::merge) fn precise() -> bool {
    LAST_PRECISE.get()
}

// String.slice takes negative positions relative to the end. charCodeAt does not.
fn slice(s: &[u16], start: i64, end: i64) -> &[u16] {
    let len = s.len() as i64;
    let idx = |p: i64| {
        if p < 0 {
            (len + p).max(0) as usize
        } else {
            p.min(len) as usize
        }
    };
    let start = idx(start);
    &s[start..idx(end).max(start)]
}
fn before(a: &[u16], pos: i64, limit: i64) -> i64 {
    if !(0..=a.len() as i64).contains(&pos) {
        return 0;
    }
    word_before(&UnitInput(a), pos as usize, limit.clamp(0, pos) as usize) as i64
}
fn after(a: &[u16], pos: i64, limit: i64) -> i64 {
    if !(0..=a.len() as i64).contains(&pos) {
        return 0;
    }
    word_after(
        &UnitInput(a),
        pos as usize,
        limit.clamp(pos, a.len() as i64) as usize,
    ) as i64
}

pub fn presentable_diff(a: &[u16], b: &[u16], options: &DiffOptions<'_>) -> Vec<Change> {
    let mut changes = diff(a, b, options);
    let mut prev = 0;
    for i in 0..changes.len() {
        let next = changes.get(i + 1).map_or(a.len() as i64, |c| c.from_a);
        let c = &mut changes[i];
        let la = c.to_a.saturating_sub(c.from_a);
        let lb = c.to_b.saturating_sub(c.from_b);
        if (la != 0 && lb != 0) || la > 3 || lb > 3 {
            let max_before = c.from_a.saturating_sub(prev);
            let max_after = next.saturating_sub(c.to_a);
            let mut left = before(a, c.from_a, prev);
            let mut right = after(a, c.to_a, next);
            if (la == 0 || lb == 0) && left != 0 && right != 0 {
                let (s, from, to) = if la != 0 {
                    (a, c.from_a, c.to_a)
                } else {
                    (b, c.from_b, c.to_b)
                };
                if la.max(lb) > left
                    && slice(a, c.from_a - left, c.from_a) == slice(s, to.saturating_sub(left), to)
                {
                    *c = c.offset(-left, -left);
                    left = 0;
                    right = after(a, c.to_a, next);
                } else if la.max(lb) > right
                    && slice(a, c.to_a, c.to_a + right)
                        == slice(s, from, from.saturating_add(right))
                {
                    *c = c.offset(right, right);
                    right = 0;
                    left = before(a, c.from_a, prev);
                }
            }
            if left != 0 || right != 0 {
                c.from_a = c.from_a.saturating_sub(left);
                c.from_b = c.from_b.saturating_sub(left);
                c.to_a = c.to_a.saturating_add(right);
                c.to_b = c.to_b.saturating_add(right);
            } else if la == 0 || lb == 0 {
                let (s, from, to) = if la == 0 {
                    (b, c.from_b, c.to_b)
                } else {
                    (a, c.from_a, c.to_a)
                };
                // Scan only actual units: out-of-bounds charCodeAt never matches LF.
                let lo = from.clamp(0, s.len() as i64) as usize;
                let hi = to.clamp(lo as i64, s.len() as i64) as usize;
                if let Some(first) = s[lo..hi].iter().position(|u| *u == 10) {
                    let n = (lo as i64 + first as i64).saturating_sub(from);
                    let last = (lo + s[lo..hi].iter().rposition(|u| *u == 10).unwrap() + 1) as i64;
                    let tail = to.saturating_sub(last);
                    if n <= max_after
                        && slice(s, from, from.saturating_add(n))
                            == slice(s, to, to.saturating_add(n))
                    {
                        *c = c.offset(n, n);
                    } else if tail <= max_before
                        && slice(s, from.saturating_sub(tail), from) == slice(s, last, to)
                    {
                        *c = c.offset(-tail, -tail);
                    }
                }
            }
        }
        prev = c.to_a;
    }
    changes.dedup_by(|next, prev| {
        if next.from_a.saturating_sub(prev.to_a) < 3 && next.from_b.saturating_sub(prev.to_b) < 3 {
            prev.to_a = next.to_a;
            prev.to_b = next.to_b;
            true
        } else {
            false
        }
    });
    changes
}
