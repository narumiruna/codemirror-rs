//! Positional word queries without converting the document to UTF-8.

mod numeric;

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
    /// Use the first unit or scalar string supplied as `wordChars`. Pass the
    /// position unchanged to language data providers, even past the document
    /// end. Within the document, also check configured fallbacks.
    pub fn char_categorizer(&self, position: usize) -> CharCategorizer {
        let data = self
            .language_data_objects_with_side(position, -1.0)
            .expect("typed language data providers");
        let extra = word_chars(&data).or_else(|| {
            if position > self.text().len() {
                return None;
            }
            self.config()
                .word_characters
                .iter()
                .find_map(|provider| (provider.0)(self, position))
        });
        CharCategorizer { extra }
    }
}

impl super::numeric::EditorState {
    /// Read word rules at the original Number offset. A checked-only provider
    /// must not see a fabricated selection or position.
    pub fn char_categorizer(&self, position: f64) -> Result<CharCategorizer, crate::EditError> {
        let context = self.context();
        let extra = word_chars(&context.language_data_objects(position, -1.)?);
        if extra.is_none()
            && !context.config().word_characters.is_empty()
            && position >= 0.
            && position <= context.text().length()
        {
            let state = self.to_checked()?;
            let position = super::numeric::index(position)?;
            let extra = context
                .config()
                .word_characters
                .iter()
                .find_map(|p| (p.0)(state, position));
            return Ok(CharCategorizer { extra });
        }
        Ok(CharCategorizer { extra })
    }
}

fn word_chars(data: &[Arc<crate::LanguageData>]) -> Option<Arc<[u16]>> {
    data.iter().find_map(|record| {
        if let Some(units) = record.get::<Arc<[u16]>>("wordChars") {
            return Some(units.clone());
        }
        if let Some(units) = record.get::<Vec<u16>>("wordChars") {
            return Some(Arc::from(units.as_slice()));
        }
        let text = record
            .get::<String>("wordChars")
            .map(String::as_str)
            .or_else(|| record.get::<Arc<str>>("wordChars").map(AsRef::as_ref))
            .or_else(|| record.get::<&str>("wordChars").copied())?;
        Some(text.encode_utf16().collect())
    })
}

impl EditorState {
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
