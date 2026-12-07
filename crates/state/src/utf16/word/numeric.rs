use crate::{
    Assoc, CharCategory,
    utf16::numeric::{EditorState, Error, SelectionRange, find_cluster_break},
};

impl EditorState {
    /// State's `wordAt` with Number coordinates. Only the String slices used
    /// for classification truncate indices. The returned endpoints do not.
    pub fn word_at(&self, position: f64) -> Result<Option<SelectionRange>, Error> {
        let line = self.snapshot().text().line_at(position)?;
        let category = self.char_categorizer(position)?;
        let text = &line.text;
        let length = text.len() as f64;
        let bound = |n: f64| {
            let n = n.trunc();
            (if n < 0. { length + n } else { n }).clamp(0., length) as usize
        };
        let word = |a, b| {
            let start = bound(a);
            category.category(&text[start..bound(b).max(start)]) == CharCategory::Word
        };
        let mut start = position - line.from;
        let mut end = start;
        while start > 0. {
            let prev =
                find_cluster_break(text, start, Assoc::Before, true).ok_or(Error::RangeError)?;
            if !word(prev, start) {
                break;
            }
            start = prev;
        }
        while end < line.to - line.from {
            let next =
                find_cluster_break(text, end, Assoc::After, true).ok_or(Error::RangeError)?;
            if !word(end, next) {
                break;
            }
            end = next;
        }
        Ok((start != end).then(|| SelectionRange::new(start + line.from, end + line.from)))
    }
}
