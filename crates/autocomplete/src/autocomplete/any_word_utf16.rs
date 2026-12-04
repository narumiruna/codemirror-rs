use std::{
    collections::HashSet,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::Assoc;

use super::{
    apply_utf16::PickedCompletion,
    ranking::utf16::Completion,
    source_utf16::{CompletionSource, CompletionSourceResult},
};

const MAX_OPTIONS: usize = 2000;
const LOOK_BEHIND: usize = 250;
const TEXT_KIND: [u16; 4] = [116, 101, 120, 116];

/// Complete words in stored line order. Use Unicode alphabetic and number
/// characters, `_`, and the first lossless `wordChars` value at the caret.
/// Exclude the occurrence at the replacement start, but keep a copy at any
/// other position. Match within 250 units before the caret. This source does
/// not reuse the pin's cached document subtrees and returns at most 2,000 words.
pub fn complete_any_word() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> = LazyLock::new(|| {
        Arc::new(|state, position, explicit| {
            let Some(line) = state.text().line_at(position) else {
                return Ok(None);
            };
            let extra = state.language_data_at::<Vec<u16>>("wordChars", position, Assoc::Before)?;
            let words = Words::new(extra.first().map_or(&[], Vec::as_slice));
            let start = line.range.start.max(position.saturating_sub(LOOK_BEHIND));
            let prefix = state
                .text()
                .iter_units(start..position)?
                .collect::<Vec<_>>();
            let from = match words.spans(&prefix).last() {
                Some(word) if word.end == prefix.len() => start + word.start,
                _ if explicit => position,
                _ => return Ok(None),
            };
            let mut seen = HashSet::new();
            let mut options = Vec::new();
            'document: for n in 1..=state.text().line_count() {
                let line = state.text().line(n).expect("existing logical line");
                let units = line.text.to_units();
                for word in words.spans(&units) {
                    if line.range.start + word.start == from
                        || !seen.insert(units[word.clone()].to_vec())
                    {
                        continue;
                    }
                    options.push(Arc::new(PickedCompletion::from(&Completion {
                        kind: Some(&TEXT_KIND),
                        ..Completion::new(&units[word])
                    })));
                    if options.len() == MAX_OPTIONS {
                        break 'document;
                    }
                }
            }
            Ok(Some(CompletionSourceResult {
                from,
                to: None,
                options: options.into(),
                filter: true,
                commit_characters: Vec::new(),
                valid_for: Some(Arc::new(move |value, _, _| {
                    words.spans(value).next() == Some(0..value.len())
                })),
            }))
        })
    });
    &SOURCE
}

struct Words(Vec<u32>);

impl Words {
    fn new(extra: &[u16]) -> Self {
        let mut raw: Vec<_> = char::decode_utf16(extra.iter().copied())
            .map(code)
            .collect();
        raw.sort_unstable();
        raw.dedup();
        Self(raw)
    }

    fn spans<'a>(&'a self, input: &'a [u16]) -> impl Iterator<Item = Range<usize>> + 'a {
        let mut offset = 0;
        let mut start = None;
        char::decode_utf16(input.iter().copied())
            .map(move |ch| {
                let at = offset;
                let class = ch
                    .as_ref()
                    .is_ok_and(|ch| ch.is_alphabetic() || ch.is_numeric() || *ch == '_');
                offset += ch.as_ref().map_or(1, |ch| ch.len_utf16());
                (at, class || self.0.binary_search(&code(ch)).is_ok())
            })
            .chain(std::iter::once((input.len(), false)))
            .filter_map(move |(at, word)| {
                if word {
                    start.get_or_insert(at);
                    None
                } else {
                    start.take().map(|start| start..at)
                }
            })
    }
}

fn code(ch: Result<char, std::char::DecodeUtf16Error>) -> u32 {
    ch.map_or_else(|err| err.unpaired_surrogate().into(), u32::from)
}
