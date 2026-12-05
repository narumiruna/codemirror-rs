//! Translation and placeholder expansion without converting units to UTF-8.

use std::{collections::BTreeMap, sync::Arc};

use crate::field_value::{Key, next_key};

use super::EditorState;

/// Exact unit strings for translation keys and values.
pub type PhraseMap = BTreeMap<Vec<u16>, Vec<u16>>;

#[derive(Clone, Debug)]
pub(super) struct Phrases {
    pub(super) map: Arc<PhraseMap>,
    pub(super) registration: Key,
}

impl Phrases {
    pub(super) fn new(map: Arc<PhraseMap>) -> Self {
        Self {
            map,
            registration: next_key(),
        }
    }
}

impl PartialEq for Phrases {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.map, &other.map)
    }
}

impl Eq for Phrases {}

impl EditorState {
    /// Translate `phrase` and replace `$` (first argument), `$2` (second),
    /// and `$$` (literal dollar). Keep unresolved markers and preserve all
    /// UTF-16 units. With no arguments, return the translated pattern as is.
    /// The first map in extension order that has the key wins.
    pub fn phrase(&self, phrase: &[u16], insert: &[&[u16]]) -> Vec<u16> {
        self.context().phrase(phrase, insert)
    }
}

pub(super) fn expand(maps: &[Phrases], phrase: &[u16], insert: &[&[u16]]) -> Vec<u16> {
    const MARKER: u16 = b'$' as u16;
    let pattern = maps
        .iter()
        .find_map(|input| input.map.get(phrase))
        .map_or(phrase, Vec::as_slice);
    if insert.is_empty() {
        return pattern.to_vec();
    }
    let mut result = Vec::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some(at) = rest.iter().position(|unit| *unit == MARKER) {
        result.extend_from_slice(&rest[..at]);
        rest = &rest[at..];
        if rest.get(1) == Some(&MARKER) {
            result.push(MARKER);
            rest = &rest[2..];
            continue;
        }
        let mut end = 1;
        let mut index: Option<usize> = Some(0);
        while let Some(unit @ 48..=57) = rest.get(end) {
            index =
                index.and_then(|value| value.checked_mul(10)?.checked_add(usize::from(*unit - 48)));
            end += 1;
        }
        let index = if end == 1 {
            Some(0)
        } else {
            index.and_then(|value| value.checked_sub(1))
        };
        result.extend_from_slice(
            index
                .and_then(|i| insert.get(i).copied())
                .unwrap_or(&rest[..end]),
        );
        rest = &rest[end..];
    }
    result.extend_from_slice(rest);
    result
}
