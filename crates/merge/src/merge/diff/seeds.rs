use std::ops::Range;

use super::{Input, trim_match};

/// Compare every possible hit of one seed, in the pin's left-to-right order.
pub(super) fn best<I: Input>(
    long: &I,
    outer: &Range<usize>,
    short: &I,
    inner: &Range<usize>,
    seed: Range<usize>,
) -> Option<(usize, usize, usize, usize)> {
    let a = long.symbols();
    let b = &short.symbols()[inner.clone()];
    if seed.len() > b.len() {
        return None;
    }
    let forward = prefix_lengths(&a[seed.start..outer.end], b, false);
    let backward = prefix_lengths(&a[outer.start..seed.start], b, true);
    let mut best = None;
    let mut best_len = 0;
    for (offset, &matched) in forward[..=b.len() - seed.len()].iter().enumerate() {
        if matched < seed.len() {
            continue;
        }
        let hit = inner.start + offset;
        let before = backward[b.len() - offset];
        let after = matched - seed.len();
        let suffix = trim_match(
            long,
            seed.start - before,
            before,
            (seed.start - outer.start).min(offset),
            hit < short.len(),
        ) as usize;
        let prefix = if long.utf16_at(seed.end) == short.utf16_at(inner.end) {
            0
        } else {
            trim_match(
                long,
                seed.end + after,
                after,
                (outer.end - seed.end).min(b.len() - offset - seed.len()),
                hit + seed.len() > 0,
            ) as usize
        };
        let x = seed.start - suffix;
        let len = suffix + seed.len() + prefix;
        let units = long.utf16_at(x + len) - long.utf16_at(x);
        if units > best_len {
            best_len = units;
            best = Some((x, hit - suffix, len, units));
        }
    }
    best
}

/// Z algorithm for pattern followed by text. Match at most pattern.len()
/// symbols. The last entry represents the empty suffix.
fn prefix_lengths<T: Eq>(pattern: &[T], text: &[T], reverse: bool) -> Vec<usize> {
    let p = pattern.len();
    let n = p + text.len();
    let at = |i: usize| {
        let (s, i) = if i < p { (pattern, i) } else { (text, i - p) };
        &s[if reverse { s.len() - 1 - i } else { i }]
    };
    let mut z = vec![0; n + 1];
    let (mut left, mut right) = (0, 0);
    for i in 1..n {
        let mut k = if i < right {
            z[i - left].min(right - i)
        } else {
            0
        };
        while k < p && i + k < n && at(k) == at(i + k) {
            k += 1;
        }
        z[i] = k;
        if i + k > right {
            left = i;
            right = i + k;
        }
    }
    z.copy_within(p..=n, 0);
    z.truncate(text.len() + 1);
    z
}
