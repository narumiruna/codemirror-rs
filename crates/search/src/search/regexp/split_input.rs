use std::ops::Range;

type WordWindow<'a> = (&'a str, Range<usize>, [Option<u16>; 2]);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SplitSide {
    Left,
    Right,
}

/// A window with one edge inside a scalar. The matcher sees the lone
/// surrogate, but only original UTF-8 boundaries can be returned.
pub(super) struct SplitInput {
    bytes: Range<usize>,
    left_units: usize,
    units: Vec<u16>,
    // Keep cumulative UTF-16 and byte offsets only where the widths differ.
    ends: Vec<(usize, usize)>,
    word_window: Option<(String, [Option<u16>; 2])>,
}

impl SplitInput {
    pub(super) fn new(rounded: &str, whole_word: bool, side: SplitSide) -> Self {
        let (bytes, left, right) = match side {
            SplitSide::Left => (4..rounded.len(), rounded[..4].encode_utf16().nth(1), None),
            SplitSide::Right => {
                let at = rounded.len() - 4;
                (0..at, None, rounded[at..].encode_utf16().next())
            }
        };
        let text = &rounded[bytes.clone()];
        let left_units = usize::from(left.is_some());
        let mut units = Vec::with_capacity(text.len() + 1);
        units.extend(left);
        let mut ends = Vec::new();
        for (at, ch) in text.char_indices() {
            units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
            if !ch.is_ascii() {
                ends.push((units.len() - left_units, at + ch.len_utf8()));
            }
        }
        units.extend(right);
        let word_window = whole_word.then(|| {
            // NUL has the cluster behavior of a lone surrogate. Pass the
            // actual unit separately for the configured word category.
            let mut window = String::with_capacity(text.len() + 1);
            if left.is_some() {
                window.push('\0');
            }
            window.push_str(text);
            if right.is_some() {
                window.push('\0');
            }
            (window, [left, right])
        });
        Self {
            bytes,
            left_units,
            units,
            ends,
            word_window,
        }
    }

    pub(super) fn captures_at(
        &self,
        regex: &regress::Regex,
        byte: usize,
    ) -> Option<regress::Match> {
        if byte > self.bytes.end {
            return None;
        }
        let byte = byte.checked_sub(self.bytes.start)?;
        let index = self.ends.partition_point(|&(_, end)| end <= byte);
        let offset = byte - self.delta(index) + self.left_units;
        regex.find_from_utf16(&self.units, offset).next()
    }

    pub(super) fn byte_range(&self, text: &str, range: Range<usize>) -> Option<Range<usize>> {
        let byte = |unit: usize| {
            let unit = unit.checked_sub(self.left_units)?;
            if unit >= self.units.len() {
                return None;
            }
            let index = self.ends.partition_point(|&(end, _)| end <= unit);
            let at = self.bytes.start + unit + self.delta(index);
            (at <= self.bytes.end && text.is_char_boundary(at)).then_some(at)
        };
        Some(byte(range.start)?..byte(range.end)?)
    }

    pub(super) fn word_window(&self, range: Range<usize>) -> Option<WordWindow<'_>> {
        let (window, units) = self.word_window.as_ref()?;
        let removed = self.bytes.start - self.left_units;
        Some((window, range.start - removed..range.end - removed, *units))
    }

    fn delta(&self, index: usize) -> usize {
        if index == 0 {
            return 0;
        }
        let (units, bytes) = self.ends[index - 1];
        bytes - units
    }
}
