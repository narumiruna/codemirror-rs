use std::ops::Range;

/// Store the cumulative (unit, byte) ends only where their widths differ.
/// A pair interior maps to a continuation byte, never to a scalar boundary.
#[derive(Default)]
pub(super) struct Input {
    pub units: Vec<u16>,
    ends: Vec<(usize, usize)>,
    skipped: usize,
    pub wide: bool,
    edges: [Option<u16>; 2],
    word_text: Option<String>,
}

impl Input {
    pub fn new(text: &str, left: bool, right: bool, whole_word: bool) -> Self {
        let mut input = Self {
            skipped: usize::from(left),
            ..Self::default()
        };
        let mut end = 0;
        for (at, ch) in text.char_indices() {
            let mut buf = [0; 2];
            let units = ch.encode_utf16(&mut buf);
            end += units.len();
            if !ch.is_ascii() {
                input.ends.push((end, at + ch.len_utf8()));
            }
            let lo = usize::from(left && at == 0);
            let hi = units.len() - usize::from(right && at + ch.len_utf8() == text.len());
            input.units.extend_from_slice(&units[lo..hi]);
            input.wide |= ch > '\u{ff}';
        }
        if whole_word && (left || right) {
            let mut word = String::new();
            if left {
                word.push('\0');
                input.edges[0] = input.units.first().copied();
            }
            word.push_str(&text[4 * usize::from(left)..text.len() - 4 * usize::from(right)]);
            if right {
                word.push('\0');
                input.edges[1] = input.units.last().copied();
            }
            input.word_text = Some(word);
        }
        input
    }

    pub fn offset(&self, byte: usize) -> Option<usize> {
        let i = self.ends.partition_point(|&(_, b)| b <= byte);
        let unit = (byte - self.delta(i)).checked_sub(self.skipped)?;
        (unit <= self.units.len()).then_some(unit)
    }
    pub fn range(&self, units: Range<usize>) -> Range<usize> {
        let byte = |u| {
            let u = u + self.skipped;
            u + self.delta(self.ends.partition_point(|&(end, _)| end <= u))
        };
        byte(units.start)..byte(units.end)
    }
    fn delta(&self, i: usize) -> usize {
        i.checked_sub(1)
            .map_or(0, |j| self.ends[j].1 - self.ends[j].0)
    }
    pub fn word_window<'a>(
        &'a self,
        text: &'a str,
        range: Range<usize>,
    ) -> (&'a str, Range<usize>, [Option<u16>; 2]) {
        let shift = 3 * usize::from(self.edges[0].is_some());
        (
            self.word_text.as_deref().unwrap_or(text),
            range.start - shift..range.end - shift,
            self.edges,
        )
    }
}
