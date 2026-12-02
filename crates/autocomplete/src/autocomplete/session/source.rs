use std::{collections::HashSet, ops::Range, sync::Arc};

use regex::Regex;

use crate::{Assoc, EditorState, LINE_SEPARATOR, Text, line_projection::logical_editor_line_view};

use super::{CompletionItem, CompletionQuery, SourceResult};

/// A suffix match in the query document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueryMatch<'a> {
    pub range: Range<usize>,
    pub text: &'a str,
}

impl CompletionQuery {
    /// Match a Rust regex directly before the caret on the same logical line.
    /// Search at most 250 UTF-16 units, rounded to a valid UTF-8 boundary.
    pub fn match_before(&self, expression: &str) -> Result<Option<QueryMatch<'_>>, regex::Error> {
        let regex = Regex::new(&format!(r"(?:{expression})\z"))?;
        let state = self.state();
        let Some(lone_cr_breaks) = breaks_on_lone_cr(state) else {
            return Ok(None);
        };
        if state.text().splits_raw_crlf(self.position) {
            return Ok(None);
        }
        Ok(find_before(
            state.text(),
            self.position,
            &regex,
            lone_cr_breaks,
        ))
    }
}

fn breaks_on_lone_cr(state: &EditorState) -> Option<bool> {
    let separator = state.context().facet(&LINE_SEPARATOR).ok()?;
    Some(separator.as_deref().is_none_or(str::is_empty))
}

fn find_before<'a>(
    text: &'a Text,
    position: usize,
    regex: &Regex,
    lone_cr_breaks: bool,
) -> Option<QueryMatch<'a>> {
    let (start, prefix) = line_prefix(text, position, lone_cr_breaks)?;
    let match_at = regex.find(prefix)?.start();
    Some(QueryMatch {
        range: start + match_at..start + prefix.len(),
        text: &prefix[match_at..],
    })
}

fn line_prefix(text: &Text, position: usize, lone_cr_breaks: bool) -> Option<(usize, &str)> {
    let line = text.line_at(position)?;
    let end = position.min(line.range.end);
    let prefix = line.text.get(..end - line.range.start)?;
    let lone_cr_breaks = lone_cr_breaks && !text.has_explicit_lines();
    let mut units = 0;
    let start = prefix
        .char_indices()
        .rev()
        .take_while(|(_, ch)| {
            units += ch.len_utf16();
            units <= 250 && !(lone_cr_breaks && *ch == '\r')
        })
        .last()
        .map_or(prefix.len(), |(at, _)| at);
    Some((line.range.start + start, &prefix[start..]))
}

/// The native equivalent of a fixed-list completion source. Build the prefix
/// classes once and use them to match the query and test result validity.
/// Symbolic lists classify UTF-16 units, but return UTF-8 byte offsets.
#[derive(Clone, Debug)]
pub struct ListSource {
    options: Arc<[CompletionItem]>,
    prefix: Arc<ListPrefix>,
}

impl ListSource {
    pub fn new(options: impl Into<Arc<[CompletionItem]>>) -> Result<Self, regex::Error> {
        let options = options.into();
        let prefix = Arc::new(ListPrefix::new(&options));
        Ok(Self { options, prefix })
    }

    /// Query a session request using its state's logical line policy.
    pub fn complete(&self, query: &CompletionQuery) -> Option<SourceResult> {
        let state = query.state();
        self.complete_with_lines(
            state.text(),
            query.position,
            query.explicit,
            breaks_on_lone_cr(state)?,
        )
    }

    /// Query a fixed list against a text snapshot without starting a session.
    /// The caller can supply a same-width logical line view. Positions and
    /// results use UTF-8 bytes. Reject a position that splits a scalar or raw CRLF ending.
    pub fn complete_at(
        &self,
        text: &Text,
        position: usize,
        explicit: bool,
    ) -> Option<SourceResult> {
        self.complete_with_lines(text, position, explicit, false)
    }

    fn complete_with_lines(
        &self,
        text: &Text,
        position: usize,
        explicit: bool,
        lone_cr_breaks: bool,
    ) -> Option<SourceResult> {
        if !text.is_char_boundary(position) || text.splits_raw_crlf(position) {
            return None;
        }
        let (start, line) = line_prefix(text, position, lone_cr_breaks)?;
        let from = match self.prefix.suffix_start(line) {
            Some(offset) => start + offset,
            None if explicit => position,
            None => return None,
        };
        let prefix = Arc::clone(&self.prefix);
        Some(
            SourceResult::new(from, self.options.clone())
                .with_valid_for(move |value, _, _| prefix.valid(value)),
        )
    }
}

#[derive(Debug)]
enum ListPrefix {
    Word,
    Mixed {
        first: HashSet<u16>,
        tail: HashSet<u16>,
    },
}

impl ListPrefix {
    fn new(options: &[CompletionItem]) -> Self {
        if options
            .iter()
            .all(|item| !item.label.is_empty() && item.label.encode_utf16().all(word_unit))
        {
            return Self::Word;
        }
        let mut first = HashSet::new();
        let mut tail = HashSet::new();
        for item in options {
            let mut units = item.label.encode_utf16();
            // An empty label contributes the key "undefined" upstream.
            first.insert(units.next().unwrap_or(u16::from(b'_')));
            tail.extend(units);
        }
        for class in [&mut first, &mut tail] {
            if class.iter().copied().any(word_unit) {
                class.extend((0..=127).filter(|&unit| word_unit(unit)));
            }
        }
        Self::Mixed { first, tail }
    }

    fn accepts(&self, unit: u16, at_start: bool) -> bool {
        match self {
            Self::Word => word_unit(unit),
            Self::Mixed { first, tail } => (if at_start { first } else { tail }).contains(&unit),
        }
    }

    fn suffix_start(&self, text: &str) -> Option<usize> {
        let mut found = None;
        // Find the earliest start of a matching suffix. A supplementary
        // character at that start uses the first class for its high surrogate
        // and the tail class for its low surrogate.
        for (at, ch) in text.char_indices().rev() {
            let mut buffer = [0; 2];
            let units = ch.encode_utf16(&mut buffer);
            if !units[1..].iter().all(|&unit| self.accepts(unit, false)) {
                break;
            }
            if self.accepts(units[0], true) {
                found = Some(at);
            }
            if !self.accepts(units[0], false) {
                break;
            }
        }
        found
    }

    fn valid(&self, text: &str) -> bool {
        let mut units = text.encode_utf16();
        match units.next() {
            Some(first) => self.accepts(first, true) && units.all(|unit| self.accepts(unit, false)),
            None => matches!(self, Self::Word),
        }
    }
}

fn word_unit(unit: u16) -> bool {
    u8::try_from(unit).is_ok_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Complete distinct words from the document, in order of first occurrence.
/// Use Unicode alphabetic and number characters, `_`, and the first
/// `wordChars` language value at the query position. Words do not cross
/// logical editor lines, even if `wordChars` contains a line break. Skip the
/// word at the replacement start, but include a copy at any other position.
/// Reuse the result only while the full replacement text is a word.
/// Return at most 2,000 options per query.
pub fn complete_any_word(query: &CompletionQuery) -> Option<SourceResult> {
    let state = query.state();
    let word_chars = state
        .language_data_objects(query.position, Assoc::Before)
        .into_iter()
        .find_map(|data| {
            data.get::<Arc<str>>("wordChars")
                .map(|value| regex::escape(value))
                .or_else(|| {
                    data.get::<&str>("wordChars")
                        .map(|value| regex::escape(value))
                })
                .or_else(|| {
                    data.get::<String>("wordChars")
                        .map(|value| regex::escape(value))
                })
        })
        .unwrap_or_default();
    let words = Regex::new(&format!(r"[\p{{Alphabetic}}\p{{Number}}_{word_chars}]+")).ok()?;
    let projected = logical_editor_line_view(&state.context()).ok()?;
    let text = projected.as_ref().unwrap_or_else(|| state.text());
    let (start, prefix) = line_prefix(text, query.position, false)?;
    let from = match words.find_iter(prefix).last() {
        Some(word) if word.end() == prefix.len() => start + word.start(),
        _ if query.explicit => query.position,
        _ => return None,
    };

    let mut position = 0;
    let mut seen = HashSet::new();
    let mut options = Vec::new();
    let mut doc = text.cursor();
    'lines: while let Some(line) = doc.next() {
        if !doc.line_break() {
            for word in words.find_iter(line) {
                if position + word.start() != from && seen.insert(word.as_str()) {
                    let mut item = CompletionItem::new(word.as_str());
                    item.kind = Some("text".into());
                    options.push(item);
                    if options.len() == 2_000 {
                        break 'lines;
                    }
                }
            }
        }
        position += line.len();
    }
    // The completion session anchors the upstream source's validity regex at both ends.
    Some(
        SourceResult::new(from, options).with_valid_for(move |text, _, _| {
            words
                .find(text)
                .is_some_and(|word| word.range() == (0..text.len()))
        }),
    )
}
