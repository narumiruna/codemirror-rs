//! UTF-16 `StringStream` compatibility for `@codemirror/streamparser` 6.0.0.
//!
//! The package exports `StringStream` at runtime and `StreamParser` only as a
//! TypeScript interface. This module provides the cursor and a Rust mode trait. It does not
//! replace the parent module's byte stream or tokenizer. The caller supplies a
//! whole line; the stream does not split it or remove line endings.
//!
//! The public `string`, `indentUnit`, `pos`, and `start` fields map to Rust
//! fields. Methods use snake case, and the `eat`, `eatWhile`, and `match`
//! overloads use separate methods. String `match` and `skipTo` return `false`
//! instead of JavaScript `null` and `undefined` on failure.
//!
//! Positions are signed integers. The indent sizes and override are nonnegative
//! integers, and the tab size must be positive. JavaScript number coercion,
//! property reflection, and mutation of private fields are not modeled.

mod regexp;
pub mod scanner_line;
mod unicode;
use unicode::lowercase;

use std::{borrow::Cow, cell::Cell, num::NonZeroUsize};

/// The type-only `StreamParser<State>` export. The host owns the mode state,
/// language data, and token loop. Names, style strings, and text are UTF-16.
/// `None` from `start_state` denotes an omitted `startState` hook.
pub trait StreamParser<Data = ()> {
    type State;
    fn token(
        &self,
        stream: &mut StringStream<'_>,
        state: &mut Self::State,
    ) -> Option<Cow<'_, [u16]>>;
    fn name(&self) -> Option<&[u16]> {
        None
    }
    fn start_state(&self, _indent_unit: usize) -> Option<Self::State> {
        None
    }
    fn blank_line(&self, _state: &mut Self::State, _indent_unit: usize) {}
    // None denotes an omitted hook. Only the host knows the state's shape
    // and can implement the default shallow object / top-level array copy.
    fn copy_state(&self, _state: &Self::State) -> Option<Self::State> {
        None
    }
    fn indent(&self, _state: &Self::State, _text_after: &[u16], _unit: usize) -> Option<isize> {
        None
    }
    fn language_data(&self) -> Option<&Data> {
        None
    }
    fn merge_tokens(&self) -> bool {
        true
    }
}

pub use regexp::{RegExp, RegExpCaptures, RegExpError, RegExpMatch};

/// The two properties that the stream reads from a caller's regex match.
pub trait StreamMatch {
    /// A single match has an index. A global result does not.
    fn index(&self) -> Option<usize>;
    /// The UTF-16 length of the first matched string, not of all captures.
    fn first_len(&self) -> usize;
}

impl StreamMatch for RegExpMatch<'_> {
    fn index(&self) -> Option<usize> {
        match self {
            Self::Single(captures) => Some(captures.index()),
            Self::Global(_) => None,
        }
    }

    fn first_len(&self) -> usize {
        self.first().len()
    }
}

/// A cursor on one line of UTF-16 code units, including unpaired surrogates.
#[derive(Debug)]
pub struct StringStream<'line> {
    pub string: &'line [u16],
    pub indent_unit: usize,
    pub pos: isize,
    pub start: isize,
    tab_size: NonZeroUsize,
    indentation_override: Option<usize>,
    column_cache: Cell<(isize, usize)>,
}

impl<'line> StringStream<'line> {
    pub fn new(string: &'line [u16], tab_size: NonZeroUsize, indent_unit: usize) -> Self {
        Self {
            string,
            indent_unit,
            pos: 0,
            start: 0,
            tab_size,
            indentation_override: None,
            column_cache: Cell::new((0, 0)),
        }
    }

    pub fn tab_size(&self) -> NonZeroUsize {
        self.tab_size
    }

    /// Set the optional fourth constructor argument, including zero.
    pub fn with_indentation_override(mut self, column: usize) -> Self {
        self.indentation_override = Some(column);
        self
    }

    /// Set the current token's start to the cursor.
    pub fn start_token(&mut self) {
        self.start = self.pos;
    }

    pub fn eol(&self) -> bool {
        self.pos >= self.string.len() as isize
    }

    pub fn sol(&self) -> bool {
        self.pos == 0
    }

    /// Return the unit at the cursor, or `None` if there is no unit there.
    pub fn peek(&self) -> Option<&'line [u16]> {
        let pos = usize::try_from(self.pos).ok()?;
        (pos < self.string.len()).then(|| &self.string[pos..pos + 1])
    }

    /// Advance one unit unless at or past the end. A negative cursor reads an
    /// empty slice and advances, as with JavaScript `charAt`.
    #[expect(clippy::should_implement_trait, reason = "matches the upstream method")]
    pub fn next(&mut self) -> Option<&'line [u16]> {
        if self.eol() {
            return None;
        }
        let text = self.peek().unwrap_or_default();
        self.pos += 1;
        Some(text)
    }

    /// Compare the string with JavaScript `charAt(pos)`. An empty pattern
    /// consumes once when there is no unit at the cursor.
    pub fn eat(&mut self, pattern: &[u16]) -> Option<&'line [u16]> {
        let text = self.peek().unwrap_or_default();
        if text != pattern {
            return None;
        }
        self.pos = self.pos.saturating_add(1);
        Some(text)
    }

    pub fn eat_if(&mut self, predicate: impl FnOnce(u16) -> bool) -> Option<&'line [u16]> {
        self.try_eat_with(|_, ch| Ok::<_, std::convert::Infallible>(predicate(ch)))
            .unwrap()
    }

    /// Call a host predicate or RegExp test on one unit. The callback can
    /// inspect and change the stream and can fail. It never runs at EOF.
    pub fn try_eat_with<E>(
        &mut self,
        predicate: impl FnOnce(&mut Self, u16) -> Result<bool, E>,
    ) -> Result<Option<&'line [u16]>, E> {
        let Some(unit) = self.peek() else {
            return Ok(None);
        };
        if predicate(self, unit[0])? {
            self.pos = self.pos.saturating_add(1);
            Ok(Some(unit))
        } else {
            Ok(None)
        }
    }

    /// Repeat a host test. If it fails, previously consumed units stay consumed.
    pub fn try_eat_while_with<E>(
        &mut self,
        mut predicate: impl FnMut(&mut Self, u16) -> Result<bool, E>,
    ) -> Result<bool, E> {
        let start = self.pos;
        while self.try_eat_with(&mut predicate)?.is_some() {}
        Ok(self.pos > start)
    }

    /// Test the expression on just the next unit. Do not test it at end of line.
    pub fn eat_regex(&mut self, pattern: &mut RegExp) -> Option<&'line [u16]> {
        self.try_eat_regex(pattern).ok().flatten()
    }

    pub fn try_eat_regex(
        &mut self,
        pattern: &mut RegExp,
    ) -> Result<Option<&'line [u16]>, RegExpError> {
        let Some(unit) = self.peek() else {
            return Ok(None);
        };
        if !pattern.try_test(unit)? {
            return Ok(None);
        }
        self.pos += 1;
        Ok(Some(unit))
    }

    pub fn eat_while(&mut self, pattern: &[u16]) -> bool {
        let start = self.pos;
        while self.eat(pattern).is_some_and(|text| !text.is_empty()) {}
        self.pos > start
    }

    pub fn eat_while_if(&mut self, mut predicate: impl FnMut(u16) -> bool) -> bool {
        let start = self.pos;
        while self.eat_if(&mut predicate).is_some() {}
        self.pos > start
    }

    pub fn eat_while_regex(&mut self, pattern: &mut RegExp) -> bool {
        self.try_eat_while_regex(pattern).unwrap_or(false)
    }

    pub fn try_eat_while_regex(&mut self, pattern: &mut RegExp) -> Result<bool, RegExpError> {
        let Some(rest) = usize::try_from(self.pos)
            .ok()
            .and_then(|pos| self.string.get(pos..))
        else {
            return Ok(false);
        };
        let count = pattern.match_units(rest)?;
        self.pos += count as isize;
        Ok(count != 0)
    }

    /// Consume ECMAScript whitespace and line terminators, including BOM and NBSP.
    pub fn eat_space(&mut self) -> bool {
        self.eat_while_if(is_space)
    }

    pub fn skip_to_end(&mut self) {
        self.pos = self.string.len() as isize;
    }

    /// Move to the next occurrence of `pattern`. As with `indexOf`, the search
    /// starts at the cursor clamped to the line. Return false if not found.
    pub fn skip_to(&mut self, pattern: &[u16]) -> bool {
        let start = self.pos.clamp(0, self.string.len() as isize) as usize;
        let offset = if pattern.is_empty() {
            0
        } else if let Some(offset) = self.string[start..]
            .windows(pattern.len())
            .position(|window| window == pattern)
        {
            offset
        } else {
            return false;
        };
        self.pos = (start + offset) as isize;
        true
    }

    /// Subtract units from the cursor without clamping to the line.
    pub fn back_up(&mut self, units: isize) {
        self.pos = self.pos.saturating_sub(units);
    }

    /// Return the column at the token start. Tabs move to the next tab stop;
    /// each other code unit adds one. The upstream cache only moves forward,
    /// so moving the token start back does not reset the cached column.
    pub fn column(&self) -> usize {
        let (from, column) = self.column_cache.get();
        if self.start <= from {
            return column;
        }
        let end = self.start.min(self.string.len() as isize);
        let column = self.count_columns(
            self.string
                .get(from as usize..end as usize)
                .unwrap_or_default()
                .iter()
                .copied(),
            column,
        );
        let column = column.saturating_add((self.start - from.max(end)) as usize);
        self.column_cache.set((self.start, column));
        column
    }

    /// Return the override or the column after the leading whitespace.
    pub fn indentation(&self) -> usize {
        self.indentation_override.unwrap_or_else(|| {
            self.count_columns(
                self.string
                    .iter()
                    .copied()
                    .take_while(|&unit| is_space(unit)),
                0,
            )
        })
    }

    /// Compare the UTF-16 prefix of the same length as `pattern` (or what is
    /// left of the line). Case-insensitive comparison lowercases each string
    /// independently, including contextual sigma and multi-unit expansions.
    /// A match advances by the original pattern length when `consume` is true.
    pub fn match_str(&mut self, pattern: &[u16], consume: bool, case_insensitive: bool) -> bool {
        let suffix = self.remaining();
        let prefix = &suffix[..pattern.len().min(suffix.len())];
        let matches = if case_insensitive {
            lowercase(prefix) == lowercase(pattern)
        } else {
            prefix == pattern
        };
        if matches && consume {
            self.pos = self.pos.saturating_add(pattern.len() as isize);
        }
        matches
    }

    /// Run JavaScript-style `String.match` on the suffix. A non-global match
    /// must start at zero, but a global result has no index to check. When
    /// consuming, advance by the length of the first match only.
    pub fn match_regex(
        &mut self,
        pattern: &mut RegExp,
        consume: bool,
    ) -> Option<RegExpMatch<'line>> {
        self.try_match_regex(pattern, consume).ok().flatten()
    }

    /// Like `match_regex`, but report a resource limit separately from a miss.
    pub fn try_match_regex(
        &mut self,
        pattern: &mut RegExp,
        consume: bool,
    ) -> Result<Option<RegExpMatch<'line>>, RegExpError> {
        self.match_regex_backing(pattern, consume, None)
    }

    /// Use the original line's V8 backing width if it is known. A UTF-16
    /// slice alone cannot distinguish compact and two-byte Latin-1 strings.
    pub fn try_match_regex_with_width(
        &mut self,
        pattern: &mut RegExp,
        consume: bool,
        wide: bool,
    ) -> Result<Option<RegExpMatch<'line>>, RegExpError> {
        self.match_regex_backing(pattern, consume, Some(wide))
    }

    fn match_regex_backing(
        &mut self,
        pattern: &mut RegExp,
        consume: bool,
        wide: Option<bool>,
    ) -> Result<Option<RegExpMatch<'line>>, RegExpError> {
        self.try_match_with(consume, |stream, suffix| {
            pattern.match_string(suffix, stream.string, wide)
        })
    }

    /// Delegate the match to a host pattern and return its result intact.
    /// The callback receives the suffix taken before it runs. As in the pin,
    /// only an indexed match that starts after zero is rejected.
    pub fn try_match_with<M: StreamMatch, E>(
        &mut self,
        consume: bool,
        matcher: impl FnOnce(&mut Self, &'line [u16]) -> Result<Option<M>, E>,
    ) -> Result<Option<M>, E> {
        let Some(matched) = matcher(self, self.remaining())? else {
            return Ok(None);
        };
        if matched.index().is_some_and(|i| i > 0) {
            return Ok(None);
        }
        if consume {
            self.pos = self.pos.saturating_add_unsigned(matched.first_len());
        }
        Ok(Some(matched))
    }

    /// Return the token using JavaScript `slice(start, pos)` bounds.
    pub fn current(&self) -> &'line [u16] {
        let from = slice_index(self.start, self.string.len());
        let to = slice_index(self.pos, self.string.len()).max(from);
        &self.string[from..to]
    }

    fn remaining(&self) -> &'line [u16] {
        &self.string[slice_index(self.pos, self.string.len())..]
    }

    fn count_columns(&self, units: impl Iterator<Item = u16>, start: usize) -> usize {
        let size = self.tab_size.get();
        units.fold(start, |column, unit| {
            let width = if unit == 9 { size - column % size } else { 1 };
            column.saturating_add(width)
        })
    }
}

fn slice_index(index: isize, len: usize) -> usize {
    if index < 0 {
        len.saturating_sub(index.unsigned_abs())
    } else {
        (index as usize).min(len)
    }
}

fn is_space(unit: u16) -> bool {
    matches!(unit, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}
