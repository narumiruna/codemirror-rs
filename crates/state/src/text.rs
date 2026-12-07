use std::{
    fmt,
    iter::FusedIterator,
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use crate::EditError;

mod iter;
pub(crate) mod layout;
pub(crate) mod subject_width;
use std::sync::Mutex;
use subject_width::{FlatWidth, SHARED_SLICE};
mod tree;

use iter::{Chunks, Lines};
pub use iter::{TextCursor, TextLineCursor};
use layout::{Layout, Span};
use tree::Tree;

/// A persistent UTF-8 document with raw or explicit logical line endings.
///
/// Positions and lengths use UTF-8 bytes, not CodeMirror's UTF-16 code units.
/// Checked ranges do not clip as CodeMirror's `slice` and `replace` do. Equality
/// compares bytes and logical line endings. Clones share a snapshot. Edits can share
/// unchanged subtrees.
///
/// CodeMirror's `EditorState` splits document and edit strings on CRLF, LF or
/// lone CR by default. Its `lineSeparator` facet uses the first configured value.
/// A nonempty value sets the exact string to split on and the separator for
/// `sliceDoc`. CodeMirror's `Text.toString()` and cursors still use LF.
///
/// [`Self::new`] keeps all bytes and treats LF and CRLF as endings.
/// [`Self::from_lines`] treats only the LF between supplied lines as an ending.
/// String conversion keeps the stored bytes.
/// For explicit output conversion, use [`Self::slice_with_line_separator`].
#[derive(Clone)]
pub struct Text(Arc<Snapshot>, Layout<Text, Mutex<FlatWidth>>);

impl Default for Text {
    fn default() -> Self {
        static EMPTY: LazyLock<Text> = LazyLock::new(|| Text(Arc::default(), Layout::default()));
        EMPTY.clone()
    }
}

#[derive(Default)]
struct Snapshot {
    tree: Tree,
    flat: OnceLock<String>,
}

/// A one-based logical line. The byte range and text exclude the line ending.
#[derive(Debug, Eq, PartialEq)]
pub struct Line<'a> {
    pub number: usize,
    pub range: Range<usize>,
    pub text: &'a str,
}

impl Text {
    pub fn new(source: impl Into<String>) -> Self {
        Self::from_tree(Tree::new(source.into()))
    }

    fn from_tree(tree: Tree) -> Self {
        if tree.len() == 0 {
            return Self::default();
        }
        let layout = Layout::from_lines(tree.breaks() + 1);
        Self::with_layout(tree, layout)
    }

    fn with_layout(tree: Tree, layout: Layout<Self, Mutex<FlatWidth>>) -> Self {
        Self(
            Arc::new(Snapshot {
                tree,
                flat: OnceLock::new(),
            }),
            layout,
        )
    }

    /// Join the given lines with LF. Unlike CodeMirror's `Text.of`, this accepts
    /// an empty array and returns an empty buffer.
    ///
    /// Each entry stays one logical line. Embedded LF and CR are content.
    /// To index LF and CRLF endings in an existing string, use [`Self::new`].
    pub fn from_lines(lines: &[&str]) -> Self {
        Self::from_tree(Tree::from_lines(lines))
    }

    /// Borrow the whole document. A multi-chunk snapshot caches the contiguous string.
    pub fn as_str(&self) -> &str {
        self.0.tree.contiguous().unwrap_or_else(|| {
            self.0
                .flat
                .get_or_init(|| self.slice_string(0..self.len()).unwrap())
        })
    }

    /// The length in UTF-8 bytes, including line endings.
    pub fn len(&self) -> usize {
        self.0.tree.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The number of logical lines. An empty buffer has one empty line.
    pub fn line_count(&self) -> usize {
        self.0.tree.breaks() + 1
    }

    /// Direct children of the logical line tree, or `None` for a leaf.
    /// The logical line ending between adjacent children belongs to neither
    /// child. Child views share the backing byte rope.
    /// For line counts above `i32::MAX`, balancing uses native counts instead
    /// of JavaScript's signed 32-bit shifts.
    pub fn children(&self) -> Option<&[Self]> {
        self.1.children(|lines, layout| {
            let start = self.line_start(lines.start + 1).unwrap();
            let end = self.line_end(lines.end);
            Self::with_layout(self.0.tree.subtree(start..end), layout)
        })
    }

    /// Whether both values refer to the same logical text node, not just equal bytes.
    pub fn same_node(&self, other: &Self) -> bool {
        self.1.same_node(&other.1)
    }

    fn line_span(&self, range: &Range<usize>) -> Span {
        let line = |at| {
            self.0
                .tree
                .chunk_at(at)
                .map_or(self.0.tree.breaks(), |c| c.breaks_before(at))
        };
        let first = line(range.start);
        let last = line(range.end);
        Span {
            lines: first..last + 1,
            cut_start: Some(range.start) != self.line_start(first + 1),
            cut_end: range.end != self.line_end(last + 1),
        }
    }

    pub fn is_char_boundary(&self, position: usize) -> bool {
        position == self.len()
            || self
                .0
                .tree
                .chunk_at(position)
                .is_some_and(|chunk| chunk.is_char_boundary(position))
    }

    pub fn is_valid_range(&self, range: Range<usize>) -> bool {
        range.start <= range.end
            && self.is_char_boundary(range.start)
            && (range.is_empty() || self.is_char_boundary(range.end))
    }

    /// Borrow a byte range. Return `None` for an invalid range or UTF-8 boundary.
    pub fn slice(&self, range: Range<usize>) -> Option<&str> {
        self.is_valid_range(range.clone())
            .then(|| self.borrow(range))
    }

    /// Copy a byte range, replacing each complete LF or CRLF ending with `separator`.
    /// Preserve a partial CRLF at either endpoint and keep lone CR as content.
    /// An empty separator removes complete endings. Use the same checks as [`Self::slice`].
    ///
    /// This is the output counterpart to CodeMirror's `sliceString` separator
    /// argument and `EditorState.sliceDoc`. It does not change the document or
    /// set a separator for input, edits, or later output.
    pub fn slice_with_line_separator(
        &self,
        range: Range<usize>,
        separator: &str,
    ) -> Option<String> {
        self.is_valid_range(range.clone())
            .then(|| iter::slice_with_line_separator(self, range, separator))
    }

    fn borrow(&self, range: Range<usize>) -> &str {
        self.chunk_slice(range.clone())
            .unwrap_or_else(|| &self.as_str()[range])
    }

    fn chunk_slice(&self, range: Range<usize>) -> Option<&str> {
        if range.is_empty() {
            Some("")
        } else {
            self.0.tree.chunk_at(range.start)?.slice(range)
        }
    }

    /// Return the requested bytes as a new document that can share storage.
    /// This uses the same checks as [`Self::slice`].
    pub fn slice_owned(&self, range: Range<usize>) -> Option<Self> {
        if !self.is_valid_range(range.clone()) {
            return None;
        }
        let layout = self.1.slice(self.line_span(&range));
        if range == (0..self.len()) {
            return Some(Self(self.0.clone(), layout));
        }
        Some(Self::with_layout(self.slice_tree(range), layout))
    }

    /// Copy only the requested range, without caching a contiguous document.
    pub fn slice_string(&self, range: Range<usize>) -> Option<String> {
        if !self.is_valid_range(range.clone()) {
            return None;
        }
        if let Some(chunk) = self.chunk_slice(range.clone()) {
            return Some(chunk.to_owned());
        }
        let mut result = String::with_capacity(range.len());
        for chunk in self.0.tree.chunks(range) {
            result.push_str(chunk);
        }
        Some(result)
    }

    pub fn range_eq(&self, range: Range<usize>, expected: &str) -> bool {
        if range.len() != expected.len() || !self.is_valid_range(range.clone()) {
            return false;
        }
        if let Some(chunk) = self.chunk_slice(range.clone()) {
            return chunk == expected;
        }
        let mut remaining = expected.as_bytes();
        for chunk in self.0.tree.chunks(range) {
            let Some(tail) = remaining.strip_prefix(chunk.as_bytes()) else {
                return false;
            };
            remaining = tail;
        }
        true
    }

    /// Compare the bytes and logical line markers in a range with a replacement.
    /// Also check whether each LF can join a preceding CR after a splice.
    pub fn range_matches_text(&self, range: Range<usize>, replacement: &Self) -> bool {
        if range == (0..self.len()) {
            if Arc::ptr_eq(&self.0, &replacement.0) {
                return true;
            }
            if self.len() != replacement.len() || !self.0.tree.same_bytes(&replacement.0.tree) {
                return false;
            }
        } else if range.len() != replacement.len()
            || !self.range_eq(range.clone(), replacement.as_str())
        {
            return false;
        }
        if !self.0.tree.has_explicit_lines() && !replacement.0.tree.has_explicit_lines() {
            return true;
        }
        let breaks_before = |position| {
            self.0.tree.chunk_at(position).map_or_else(
                || self.0.tree.breaks(),
                |chunk| chunk.breaks_before(position),
            )
        };
        let first = breaks_before(range.start);
        let count = breaks_before(range.end) - first;
        count == replacement.0.tree.breaks()
            && (0..count).all(|index| {
                let offset = replacement.0.tree.break_at(index).unwrap();
                let lf = range.start + offset;
                Some(lf) == self.0.tree.break_at(first + index)
                    && self.lf_joins_cr(lf) == replacement.lf_joins_cr(offset)
            })
    }

    /// Split on recorded LF boundaries but retain every CR byte. This is
    /// the change-set wire format, not the native view of a raw CRLF line.
    pub(crate) fn change_wire_lines(&self) -> impl Iterator<Item = &str> {
        let mut start = 0;
        (0..self.line_count()).map(move |index| {
            let end = self.0.tree.break_at(index).unwrap_or(self.len());
            let line = self.borrow(start..end);
            start = end + 1;
            line
        })
    }

    /// Return a new buffer with a byte range replaced. Do not change the original.
    /// Treat inserted LF and CRLF as endings as in [`Self::new`]. To preserve
    /// line content from an explicit-lines insert, use [`Self::replace_text`].
    ///
    /// # Errors
    ///
    /// Return [`EditError::InvalidRange`] for a reversed or out-of-bounds range,
    /// or a range with an endpoint inside a UTF-8 character. Do not clip the range.
    /// Return [`EditError::LengthOverflow`] if the result would exceed `isize::MAX` bytes.
    pub fn replace(&self, range: Range<usize>, insert: impl AsRef<str>) -> Result<Self, EditError> {
        if !self.is_valid_range(range.clone()) {
            return Err(EditError::InvalidRange);
        }
        let insert = insert.as_ref();
        Self::checked_edit_len(self.len(), range.len(), insert.len())?;
        self.replace_text(range, &Self::new(insert))
    }

    /// Replace a byte range with an existing document. Share unaffected
    /// storage from both inputs without converting the insert to a string.
    /// Return [`EditError::InvalidRange`] under the same rules as [`Self::replace`].
    /// Return [`EditError::LengthOverflow`] if the result would exceed `isize::MAX` bytes.
    pub fn replace_text(&self, range: Range<usize>, insert: &Self) -> Result<Self, EditError> {
        if !self.is_valid_range(range.clone()) {
            return Err(EditError::InvalidRange);
        }
        Self::checked_edit_len(self.len(), range.len(), insert.len())?;
        let layout = self
            .1
            .replace(self.line_span(&range), &insert.1, insert.is_empty());
        // At a document edge the splice does not split a stored string.
        // Keep its backing tree, even when a string contains wide units.
        if range.is_empty()
            && insert.is_empty()
            && (range.start == 0 || range.start == self.len() || !self.0.tree.wide())
        {
            return Ok(Self(self.0.clone(), layout));
        }
        if range == (0..self.len()) {
            return Ok(Self(insert.0.clone(), layout));
        }
        Ok(Self::with_layout(
            self.slice_tree(0..range.start)
                .concat(insert.0.tree.clone())
                .concat(self.slice_tree(range.end..self.len())),
            layout,
        ))
    }

    pub(crate) fn checked_edit_len(
        len: usize,
        removed: usize,
        insert: usize,
    ) -> Result<usize, EditError> {
        (len - removed)
            .checked_add(insert)
            .filter(|len| *len <= isize::MAX as usize)
            .ok_or(EditError::LengthOverflow)
    }

    /// Return the concatenated bytes in a new buffer. Do not insert a separator.
    ///
    /// # Panics
    ///
    /// The result cannot exceed `isize::MAX` bytes. For a checked splice, use
    /// [`Self::append_text`] or [`Self::replace`].
    pub fn append(&self, other: impl AsRef<str>) -> Self {
        let end = self.len();
        self.replace(end..end, other)
            .expect("length of appended text")
    }

    /// Join two documents without inserting a separator or flattening either one.
    /// Return [`EditError::LengthOverflow`] if the result would exceed `isize::MAX` bytes.
    pub fn append_text(&self, other: &Self) -> Result<Self, EditError> {
        let end = self.len();
        self.replace_text(end..end, other)
    }

    /// Get a logical line by its one-based number, or `None` if it does not exist.
    pub fn line(&self, number: usize) -> Option<Line<'_>> {
        if !(1..=self.line_count()).contains(&number) {
            return None;
        }
        let range = self.line_start(number)?..self.line_end(number);
        Some(Line {
            number,
            text: self.borrow(range.clone()),
            range,
        })
    }

    /// The line at a byte boundary. Both bytes of CRLF belong to the preceding line.
    pub fn line_at(&self, position: usize) -> Option<Line<'_>> {
        let breaks = if position == self.len() {
            self.0.tree.breaks()
        } else {
            let chunk = self.0.tree.chunk_at(position)?;
            if !chunk.is_char_boundary(position) {
                return None;
            }
            chunk.breaks_before(position)
        };
        self.line(breaks + 1)
    }

    fn line_start(&self, number: usize) -> Option<usize> {
        match number {
            0 => None,
            1 => Some(0),
            _ => self.0.tree.break_at(number - 2).map(|lf| lf + 1),
        }
    }

    fn line_end(&self, number: usize) -> usize {
        self.0
            .tree
            .break_at(number - 1)
            .map_or(self.len(), |lf| self.ending_start(lf))
    }

    // Get line bounds without flattening or copying a long line during an edit.
    fn bounds_at(&self, at: usize) -> Range<usize> {
        let line = self
            .0
            .tree
            .chunk_at(at)
            .map_or(self.0.tree.breaks(), |c| c.breaks_before(at))
            + 1;
        self.line_start(line).unwrap()..self.line_end(line)
    }

    fn shared_slice(&self, part: Range<usize>) -> bool {
        self.0
            .tree
            .chunks(part)
            .flat_map(str::encode_utf16)
            .take(SHARED_SLICE)
            .count()
            == SHARED_SLICE
    }

    fn slice_tree(&self, range: Range<usize>) -> Tree {
        let mut piece = self.0.tree.subtree(range.clone());
        if !self.0.tree.wide() || range.is_empty() {
            return piece;
        }
        let mut retain = |line: Range<usize>| {
            let part = line.start.max(range.start)..line.end.min(range.end);
            if part.is_empty() || part == line {
                return;
            }
            let local = part.start - range.start..part.end - range.start;
            if !self.shared_slice(part.clone()) {
                piece.mark_width(local, false);
            } else if !piece.has_width(local.clone()) && self.0.tree.has_width(line.clone()) {
                let at = if part.start > line.start {
                    local.start
                } else {
                    local.end - 1
                };
                piece.mark_width(at..at + 1, true);
            }
        };
        if range.start > 0 {
            retain(self.bounds_at(range.start));
        }
        if range.end < self.len() {
            let line = self.bounds_at(range.end);
            if range.start == 0 || line.start > range.start {
                retain(line);
            }
        }
        piece
    }

    /// Width of a scalar-aligned Search subject in this snapshot. The unit count
    /// and visible width describe the projected window, not the raw byte length.
    #[doc(hidden)]
    pub fn search_subject_is_wide(
        &self,
        range: Range<usize>,
        units: usize,
        visible_wide: bool,
        multiline: bool,
    ) -> bool {
        if !self.0.tree.wide() {
            return false;
        }
        let width = |r: Range<usize>| {
            let piece = |line: Range<usize>| {
                let part = line.start.max(r.start)..line.end.min(r.end);
                !part.is_empty()
                    && if self.shared_slice(part.clone()) {
                        self.0.tree.has_width(line)
                    } else {
                        self.borrow(part).chars().any(|c| c > '\u{ff}')
                    }
            };
            let first = self.bounds_at(r.start);
            if piece(first.clone()) {
                return true;
            }
            if first.end >= r.end {
                return false;
            }
            let last = self.bounds_at(r.end);
            (first.end < last.start && self.0.tree.has_width(first.end..last.start)) || piece(last)
        };
        if multiline {
            self.1
                .cache()
                .lock()
                .expect("subject width cache poisoned")
                .request(range.clone(), units >= SHARED_SLICE, || visible_wide, width)
        } else {
            visible_wide || width(range)
        }
    }

    /// Whether this snapshot carries explicitly indexed line content.
    #[doc(hidden)]
    pub fn has_explicit_lines(&self) -> bool {
        self.0.tree.has_explicit_lines()
    }

    /// Whether the position lies between the CR and LF of one raw line ending.
    #[doc(hidden)]
    pub fn splits_raw_crlf(&self, position: usize) -> bool {
        self.ending_start(position) != position
    }

    fn lf_joins_cr(&self, lf: usize) -> bool {
        self.0
            .tree
            .chunk_at(lf)
            .is_some_and(|chunk| chunk.joins_cr_at(lf))
    }

    fn ending_start(&self, lf: usize) -> usize {
        lf - usize::from(
            self.lf_joins_cr(lf)
                && lf
                    .checked_sub(1)
                    .and_then(|cr| self.0.tree.chunk_at(cr).map(|chunk| chunk.byte(cr)))
                    == Some(b'\r'),
        )
    }

    /// Start a forward cursor over nonempty line content and line endings.
    pub fn cursor(&self) -> TextCursor<'_> {
        TextCursor::new(self, None)
    }

    /// Start a cursor between two byte offsets. If `from > to`, walk in reverse
    /// chunk order without reversing bytes. Equal endpoints give no chunks.
    /// Both offsets must be UTF-8 boundaries in the document. An offset inside
    /// CRLF is valid and limits the line-ending chunk to the included byte.
    /// Once the cursor reaches `to`, a negative skip cannot restart it.
    ///
    /// The first signed skip follows CodeMirror's `iterRange` if neither bound
    /// splits CRLF:
    /// - A negative forward skip reads from twice the offset of `from`, capped
    ///   at `to`, regardless of the skip magnitude. This calculation counts
    ///   UTF-16 units and counts CRLF as one unit. The resulting offset must
    ///   map to an original byte boundary.
    /// - A positive reverse skip reads from the document end, even if the
    ///   chunk can extend past `from`. A zero step returns to `from` if the
    ///   cursor is still beyond it.
    /// - A negative reverse skip can read from that many bytes after `from`.
    ///   If this would go past the document end, read from `from` instead.
    ///
    /// After a reverse cursor enters the range, if neither bound splits CRLF:
    /// - A positive skip is at most the byte distance back to `from`. If a step
    ///   lands exactly on `from`, the next positive skip advances without skipping.
    /// - A negative skip is at most the byte distance to `to`. It can read past
    ///   `from`. If its target is past the document end, read from `from` instead.
    ///
    /// Use [`Self::iter_range`] for a double-ended iterator over an ascending range.
    pub fn cursor_range(&self, from: usize, to: usize) -> Option<TextCursor<'_>> {
        self.is_valid_range(from.min(to)..from.max(to))
            .then(|| TextCursor::new(self, Some((from, to))))
    }

    /// Iterate over nonempty line content and LF or CRLF endings as separate chunks.
    /// Join the chunks in forward order to recover the original bytes.
    /// Use `rev()` to reverse the order of the chunks, not their bytes.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &str> + FusedIterator {
        Chunks::new(self, 0..self.len(), true)
    }

    /// Iterate over a byte range with the same checks as [`Self::slice`].
    /// Use `rev()` for reverse order. An endpoint inside CRLF limits the
    /// line-ending chunk to the included byte.
    pub fn iter_range(
        &self,
        range: Range<usize>,
    ) -> Option<impl DoubleEndedIterator<Item = &str> + FusedIterator> {
        self.iter_range_with_crlf(range, true)
    }

    /// When `join_crlf` is false, return each recorded line ending as an LF
    /// chunk. A CR before it belongs to the preceding content chunk. This does
    /// not change stored line boundaries, caret positions, or source bytes.
    #[doc(hidden)]
    pub fn iter_range_with_crlf(
        &self,
        range: Range<usize>,
        join_crlf: bool,
    ) -> Option<impl DoubleEndedIterator<Item = &str> + FusedIterator> {
        self.is_valid_range(range.clone())
            .then(|| Chunks::new(self, range, join_crlf))
    }

    /// Start a forward cursor over line content, including any final empty line.
    /// This is the signed byte-skip counterpart to CodeMirror's `iterLines()`.
    /// For a double-ended iterator over complete lines, use [`Self::iter_lines`].
    pub fn line_cursor(&self) -> TextLineCursor<'_> {
        TextLineCursor::new(self, None)
    }

    /// Start a signed byte-skip cursor over a one-based range of lines.
    /// The end line is excluded and may be `line_count() + 1`. The start
    /// must be an existing line and the range must be ascending or empty.
    /// An empty range yields one empty item, as in CodeMirror. The first
    /// negative skip reads from twice the range's start offset, capped at
    /// the end, regardless of the skip magnitude. This calculation counts
    /// UTF-16 units and treats CRLF as one unit. It must land on a byte boundary.
    /// Other skips count bytes. Once the cursor reaches the end of the range,
    /// it cannot rewind.
    pub fn line_cursor_range(&self, range: Range<usize>) -> Option<TextLineCursor<'_>> {
        let lines = self.line_count();
        if range.start > range.end || range.end > lines + 1 || range.start > lines {
            return None;
        }
        let start = self.line_start(range.start)?;
        let end = if range.is_empty() {
            start
        } else {
            self.line_end(range.end - 1)
        };
        Some(TextLineCursor::new(self, Some(start..end)))
    }

    /// Iterate over line content without endings, including any final empty line.
    pub fn iter_lines(
        &self,
    ) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator + FusedIterator {
        Lines::new(self, 1..self.line_count() + 1)
    }

    /// Iterate over a one-based, end-exclusive range of logical lines without endings.
    /// Both endpoints must be in `1..=line_count() + 1` and in ascending order.
    /// Empty lines yield `""`. Equal endpoints yield no items, unlike CodeMirror's
    /// `iterLines` cursor, which can yield an empty string for a collapsed range.
    pub fn iter_line_range(
        &self,
        range: Range<usize>,
    ) -> Option<impl DoubleEndedIterator<Item = &str> + ExactSizeIterator + FusedIterator> {
        (range.start > 0 && range.start <= range.end && range.end <= self.line_count() + 1)
            .then(|| Lines::new(self, range))
    }

    /// Collect the same borrowed line content as [`Self::iter_lines`].
    /// Rebuilding with [`Self::from_lines`] preserves line content but uses
    /// an LF ending even if the original ending was CRLF.
    pub fn to_lines(&self) -> Vec<&str> {
        self.iter_lines().collect()
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        if self.len() != other.len() || self.line_count() != other.line_count() {
            return false;
        }
        if !self.0.tree.same_bytes(&other.0.tree) {
            return false;
        }
        if !self.0.tree.has_explicit_lines() && !other.0.tree.has_explicit_lines() {
            return true;
        }
        (0..self.0.tree.breaks()).all(|index| {
            let left = self.0.tree.break_at(index).unwrap();
            Some(left) == other.0.tree.break_at(index)
                && self.ending_start(left) == other.ending_start(left)
        })
    }
}

impl Eq for Text {}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Text")
            .field("len", &self.len())
            .field("line_count", &self.line_count())
            .finish_non_exhaustive()
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(source) = self
            .0
            .tree
            .contiguous()
            .or_else(|| self.0.flat.get().map(String::as_str))
        {
            return f.pad(source);
        }
        if f.width().is_some() || f.precision().is_some() {
            return f.pad(&self.slice_string(0..self.len()).unwrap());
        }
        for chunk in self.0.tree.chunks(0..self.len()) {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
