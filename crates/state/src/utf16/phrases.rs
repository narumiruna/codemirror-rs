//! Translation and placeholder expansion without converting units to UTF-8.

use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

use crate::ConfigurationError;

use super::{
    EditorState, Facet, StateContext,
    facets::{FacetGroup, Provider, Source},
};

/// Exact unit strings for translation keys and values.
pub type PhraseMap = BTreeMap<Vec<u16>, Vec<u16>>;

/// Ordered fixed and computed translations. The first map with the key wins.
/// The output is reused when the same map allocations occur in the same order.
pub static PHRASES: LazyLock<Facet<Arc<PhraseMap>, Vec<Arc<PhraseMap>>>> =
    LazyLock::new(|| Facet::collect_by(Arc::ptr_eq));

pub(super) fn fixed_map(provider: &Provider) -> Option<&Arc<PhraseMap>> {
    match &provider.source {
        Source::Static(values) => values.first()?.downcast_ref(),
        Source::Dynamic { .. } => None,
    }
}

pub(super) fn same_phrase_settings(a: &FacetGroup, b: &FacetGroup) -> bool {
    // StateConfig has always compared fixed maps by map identity, not by
    // registration identity. The resolver still tracks each provider key.
    a.providers.len() == b.providers.len()
        && a.providers.iter().zip(&b.providers).all(|(a, b)| {
            a.key == b.key
                || fixed_map(a)
                    .zip(fixed_map(b))
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
        })
}

impl EditorState {
    /// Translate `phrase` and replace `$` (first argument), `$2` (second),
    /// and `$$` (literal dollar). Keep unresolved markers and preserve all
    /// UTF-16 units. With no arguments, return the translated pattern as is.
    /// The first map in extension order that has the key wins.
    pub fn phrase(&self, phrase: &[u16], insert: &[&[u16]]) -> Vec<u16> {
        self.context().phrase(phrase, insert)
    }
}

impl StateContext<'_> {
    /// Translate a unit phrase. See [`EditorState::phrase`].
    ///
    /// # Panics
    /// Panics if the phrase facet cannot resolve. Use [`Self::try_phrase`]
    /// in field and facet callbacks to return configuration errors.
    pub fn phrase(&self, phrase: &[u16], insert: &[&[u16]]) -> Vec<u16> {
        self.try_phrase(phrase, insert)
            .expect("resolved phrase maps")
    }

    /// Translate with the effective maps, returning errors such as a dependency cycle.
    pub fn try_phrase(
        &self,
        phrase: &[u16],
        insert: &[&[u16]],
    ) -> Result<Vec<u16>, ConfigurationError> {
        let maps = self.facet(&PHRASES)?;
        Ok(expand(&maps, phrase, insert))
    }
}

fn expand(maps: &[Arc<PhraseMap>], phrase: &[u16], insert: &[&[u16]]) -> Vec<u16> {
    const MARKER: u16 = b'$' as u16;
    let pattern = maps
        .iter()
        .find_map(|map| map.get(phrase))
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
