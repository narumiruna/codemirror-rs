//! Positional word queries without converting the document to UTF-8.

use std::{ops::Range, sync::Arc};

use crate::{
    Assoc, CharCategory,
    word::{is_space, is_word},
};

use super::{EditorState, find_cluster_break};

pub(super) type WordCharacters = dyn Fn(&EditorState, usize) -> Option<Arc<[u16]>> + Send + Sync;

/// The word-character rule at one position in a lossless document.
#[derive(Clone, Debug, Default)]
pub struct CharCategorizer {
    extra: Option<Arc<[u16]>>,
}

impl CharCategorizer {
    /// Classify a cluster. Lone surrogates are not letters or whitespace.
    /// An extra word character can match either unit of a supplementary
    /// character. Whitespace-only clusters always have category `Space`.
    pub fn category(&self, cluster: &[u16]) -> CharCategory {
        let mut all_space = true;
        for point in char::decode_utf16(cluster.iter().copied()) {
            match point {
                Ok(ch) if is_word(ch) => return CharCategory::Word,
                Ok(ch) if is_space(ch) => {}
                _ => all_space = false,
            }
        }
        if all_space {
            CharCategory::Space
        } else if self
            .extra
            .as_ref()
            .is_some_and(|extras| cluster.iter().any(|unit| extras.contains(unit)))
        {
            CharCategory::Word
        } else {
            CharCategory::Other
        }
    }
}

impl EditorState {
    /// Use the first typed `wordChars` value (`Arc<[u16]>` or `Vec<u16>`)
    /// from language data on the preceding side. If none is present, use the
    /// first configured word-character fallback. Offsets past the end call
    /// no providers.
    pub fn char_categorizer(&self, position: usize) -> CharCategorizer {
        let extra = if position <= self.text().len() {
            let data = self
                .language_data_objects(position, Assoc::Before)
                .expect("typed language data providers");
            data.iter()
                .find_map(|record| {
                    record.get::<Arc<[u16]>>("wordChars").cloned().or_else(|| {
                        record
                            .get::<Vec<u16>>("wordChars")
                            .map(|units| Arc::from(units.as_slice()))
                    })
                })
                .or_else(|| {
                    self.config()
                        .word_characters
                        .iter()
                        .find_map(|provider| (provider.0)(self, position))
                })
        } else {
            None
        };
        CharCategorizer { extra }
    }

    /// Return the word around a UTF-16 position on its stored line. The
    /// result can end inside a surrogate pair, and it never crosses a
    /// stored break. Return `None` for an invalid offset or no word.
    pub fn word_range_at(&self, position: usize) -> Option<Range<usize>> {
        let line = self.text().line_at(position)?;
        let text = line.text.to_units();
        let cat = self.char_categorizer(position);
        let (mut start, mut end) = (position - line.range.start, position - line.range.start);
        while start > 0 {
            let previous = find_cluster_break(&text, start, Assoc::Before, true)?;
            if cat.category(&text[previous..start]) != CharCategory::Word {
                break;
            }
            start = previous;
        }
        while end < text.len() {
            let next = find_cluster_break(&text, end, Assoc::After, true)?;
            if cat.category(&text[end..next]) != CharCategory::Word {
                break;
            }
            end = next;
        }
        (start != end).then_some(line.range.start + start..line.range.start + end)
    }
}
