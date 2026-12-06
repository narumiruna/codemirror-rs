use std::ops::Range;

use super::Text;

/// Order in which a text cursor reads chunks. The units in a chunk keep their
/// original order in both directions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Forward,
    Reverse,
}

impl Direction {
    fn sign(self) -> i128 {
        match self {
            Self::Forward => 1,
            Self::Reverse => -1,
        }
    }
}

/// A cursor over nonempty line content and stored breaks. Each stored break
/// is a separate chunk that contains one LF unit. CR and LF within a stored
/// line are content, not breaks. Chunks are persistent [`Text`] slices.
///
/// Use [`Text::cursor`], [`Text::cursor_range`], or [`Text::cursor_range_signed`]
/// to start a cursor. Call [`Iterator::next`] to advance without skipping.
/// This iterator is not fused: a signed skip can produce more chunks after a
/// step returned `None`.
#[derive(Debug)]
pub struct TextCursor<'a> {
    text: &'a Text,
    direction: Direction,
    raw_position: usize,
    range: Option<RangeCursor>,
    value: Text,
    done: bool,
}

/// A cursor over logical lines, including empty lines. It omits stored breaks.
/// Its chunks share the original text snapshot.
#[derive(Debug)]
pub struct LineCursor<'a> {
    inner: TextCursor<'a>,
    after_break: bool,
    value: Text,
    done: bool,
}

#[derive(Debug)]
struct RangeCursor {
    // CodeMirror tracks this separately from the raw cursor. In particular,
    // a reverse skip can put it past document end. Keep the integer math
    // wider than a document offset or a signed skip.
    position: i128,
    lower: i128,
    upper: i128,
}

impl Text {
    /// Start a cursor over the whole document, like CodeMirror's `Text.iter`.
    pub fn cursor(&self, direction: Direction) -> TextCursor<'_> {
        TextCursor {
            text: self,
            direction,
            raw_position: match direction {
                Direction::Forward => 0,
                Direction::Reverse => self.len(),
            },
            range: None,
            value: Text::default(),
            done: false,
        }
    }

    /// Start a cursor like CodeMirror's `Text.iterRange(from, to)`. If `from`
    /// is greater than `to`, read in reverse. Equal endpoints give no chunks.
    /// Return `None` if either offset is beyond the document end. Any offset
    /// within the document is valid, including between the units of a pair.
    /// For endpoints outside the document, use [`Self::cursor_range_signed`].
    ///
    /// With no skips, the endpoints bound the returned chunks. Signed skips
    /// follow CodeMirror's range rules and can read outside the upper bound
    /// in reverse. See [`TextCursor::next_with_skip`].
    pub fn cursor_range(&self, from: usize, to: usize) -> Option<TextCursor<'_>> {
        // Document lengths fit in isize, so the checked endpoints do too.
        (from.max(to) <= self.len()).then(|| self.cursor_range_signed(from as isize, to as isize))
    }

    /// Start a range cursor with CodeMirror's signed UTF-16 endpoints.
    /// If `from` is greater than `to`, read in reverse. Unlike
    /// [`Self::cursor_range`], this accepts endpoints outside the document.
    /// It does not clip them: they still control skips and when the range
    /// ends, even though the cursor can only return text from the document.
    /// If the range has not ended, a signed skip can resume iteration after
    /// reaching a document edge.
    pub fn cursor_range_signed(&self, from: isize, to: isize) -> TextCursor<'_> {
        let mut cursor = self.cursor(if from > to {
            Direction::Reverse
        } else {
            Direction::Forward
        });
        cursor.range = Some(RangeCursor {
            position: cursor.raw_position as i128,
            lower: from.min(to) as i128,
            upper: from.max(to) as i128,
        });
        cursor
    }

    /// Iterate over all logical lines, like CodeMirror's `Text.iterLines()`.
    pub fn cursor_lines(&self) -> LineCursor<'_> {
        LineCursor::new(self.cursor(Direction::Forward))
    }

    /// Iterate over the one-based line interval from `from` up to but not
    /// including `to`. `to` may be one past the last line. Match the pin's
    /// empty-interval behavior: yield one empty item if `to <= from`.
    /// Return `None` for an invalid `from` or a `to` greater than the last
    /// line number plus one.
    pub fn cursor_line_range(&self, from: usize, to: usize) -> Option<LineCursor<'_>> {
        let start = self.line(from)?.range.start;
        let end = if to == self.line_count() + 1 {
            self.len()
        } else if to <= from {
            start
        } else {
            self.line(to - 1)?.range.end
        };
        Some(LineCursor::new(self.cursor_range(start, end)?))
    }
}

impl TextCursor<'_> {
    /// The last chunk, or empty text before the first step or after a step
    /// that returned `None`.
    pub fn value(&self) -> &Text {
        &self.value
    }

    /// Whether the last chunk is a stored break (not a content LF).
    pub fn line_break(&self) -> bool {
        self.value.line_count() == 2
    }

    /// Whether the last step returned `None`. This is false before the first
    /// step, even for an empty document or range.
    pub fn done(&self) -> bool {
        self.done
    }

    /// Skip code units in the cursor's direction, then return the next chunk.
    /// A negative skip goes against the direction. The whole-document cursor
    /// starts at the relevant document edge and counts from the far edge of
    /// its last chunk thereafter. A negative skip can restart it after `None`.
    ///
    /// A range cursor uses CodeMirror's `iterRange` skip rules. They also
    /// account for the distance from its internal position to the range's
    /// bounds. With in-bounds endpoints, the first negative skip in a forward
    /// range reads from twice `from` (capped at `to`). The first positive skip
    /// in reverse reads from the document end, even when that is above `from`.
    /// At the directional endpoint, a range cursor cannot rewind.
    pub fn next_with_skip(&mut self, skip: isize) -> Option<Text> {
        self.value = self
            .next_span(skip as i128)
            .map_or_else(Text::default, |span| {
                self.text.slice(span).expect("valid cursor chunk")
            });
        self.done = self.value.is_empty();
        (!self.done).then(|| self.value.clone())
    }

    fn next_span(&mut self, skip: i128) -> Option<Range<usize>> {
        let (skip, limit) = match &self.range {
            Some(range) => range.step(skip, self.direction)?,
            None => (skip, self.text.len() as i128),
        };
        let span = self.raw_span(skip);
        if let Some(range) = &mut self.range {
            // Count the raw chunk before applying the range limit.
            range.position +=
                (skip + span.as_ref().map_or(0, Range::len) as i128) * self.direction.sign();
        }
        let span = span?;
        let len = limit.min(span.len() as i128) as usize;
        (len != 0).then(|| match self.direction {
            Direction::Forward => span.start..span.start + len,
            Direction::Reverse => span.end - len..span.end,
        })
    }

    fn raw_span(&mut self, skip: i128) -> Option<Range<usize>> {
        let len = self.text.len();
        // A raw negative skip walks backward, then walks forward over the
        // returned chunk. This is equivalent to seeking to the clamped target.
        let target = (self.raw_position as i128 + skip * self.direction.sign())
            .clamp(0, len as i128) as usize;
        self.raw_position = target;
        let unit = match self.direction {
            Direction::Forward if target < len => target,
            Direction::Forward => return None,
            Direction::Reverse => target.checked_sub(1)?,
        };
        let line = self.text.line_at(unit)?.range;
        let span = if unit == line.end {
            unit..unit + 1
        } else {
            match self.direction {
                Direction::Forward => target..line.end,
                Direction::Reverse => line.start..target,
            }
        };
        self.raw_position = match self.direction {
            Direction::Forward => span.end,
            Direction::Reverse => span.start,
        };
        Some(span)
    }
}

impl Iterator for TextCursor<'_> {
    type Item = Text;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_with_skip(0)
    }
}

impl<'a> LineCursor<'a> {
    fn new(inner: TextCursor<'a>) -> Self {
        Self {
            inner,
            after_break: true,
            value: Text::default(),
            done: false,
        }
    }

    /// The last line content, including the value of the underlying cursor
    /// if a signed skip moved it after the line cursor reached `done`.
    pub fn value(&self) -> &Text {
        &self.value
    }

    /// Whether line iteration has ended. Once set, this flag stays set.
    pub fn done(&self) -> bool {
        self.done
    }

    /// Skip units on the underlying text cursor, then read a line. The skip
    /// may leave the cursor partway through a line. Only the first step of
    /// the underlying cursor uses `skip`; stored breaks are omitted.
    pub fn next_with_skip(&mut self, skip: isize) -> Option<Text> {
        let mut chunk = self.inner.next_with_skip(skip);
        if self.inner.line_break() && !self.after_break {
            self.after_break = true;
            chunk = self.inner.next();
        }
        self.value = match chunk {
            None if self.after_break => {
                self.after_break = false;
                Text::default()
            }
            None => {
                self.done = true;
                Text::default()
            }
            Some(_) if self.inner.line_break() => Text::default(),
            Some(chunk) => {
                self.after_break = false;
                chunk
            }
        };
        (!self.done).then(|| self.value.clone())
    }
}

impl Iterator for LineCursor<'_> {
    type Item = Text;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_with_skip(0)
    }
}

impl RangeCursor {
    // Apply PartialTextCursor's signed clamp before adding the distance to
    // the range. In reverse, a requested positive skip can become negative.
    fn step(&self, skip: i128, direction: Direction) -> Option<(i128, i128)> {
        let (lead, remaining) = match direction {
            Direction::Forward => (self.lower - self.position, self.upper - self.position),
            Direction::Reverse => (self.position - self.upper, self.position - self.lower),
        };
        if remaining <= 0 {
            return None;
        }
        let skip = match skip.cmp(&0) {
            std::cmp::Ordering::Less => skip.max(self.lower - self.position),
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => skip.min(self.upper - self.position),
        };
        let skip = (skip + lead.max(0)).min(remaining);
        Some((skip, remaining - skip))
    }
}
