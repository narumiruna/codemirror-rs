use codemirror_state::{
    Assoc, CharCategory, EditError,
    utf16::{EditorState, RangeEdit},
};

use super::{CloseBracketSyntax, next_char, pair, skip};

pub(super) fn insert(
    state: &EditorState,
    pos: usize,
    token: &[u16],
    allow_triple: bool,
    prefixes: &[Vec<u16>],
    tracked: bool,
    syntax: Option<&dyn CloseBracketSyntax>,
) -> Result<Option<RangeEdit>, EditError> {
    let node_starts_at = |pos| {
        let Some(tree) = syntax else { return false };
        tree.resolve(pos + 1, None)
            .is_some_and(|node| tree.parent(node).is_some() && tree.range(node).start == pos)
    };
    let next = next_char(state.text(), pos);
    if next == token {
        if node_starts_at(pos) {
            return pair(state, pos, token, token).map(Some);
        }
        if tracked {
            if allow_triple {
                let triple = token.repeat(3);
                let end = (pos + triple.len()).min(state.text().len());
                if state.slice_doc(pos..end)? == triple {
                    return skip(state, pos, &triple).map(Some);
                }
            }
            return skip(state, pos, token).map(Some);
        }
    } else {
        let twice = 2 * token.len();
        if allow_triple
            && let Some(from) = pos.checked_sub(twice)
            && state.slice_doc(from..pos)? == token.repeat(2)
            && can_start(state, from, prefixes)?.is_some_and(node_starts_at)
        {
            return pair(state, pos, token, &token.repeat(3)).map(Some);
        }
        if state.char_categorizer(pos).category(&next) != CharCategory::Word
            && can_start(state, pos, prefixes)?.is_some()
            && !probably_in_string(state, pos, token, prefixes, syntax)?
        {
            return pair(state, pos, token, token).map(Some);
        }
    }
    Ok(None)
}

fn can_start(
    state: &EditorState,
    pos: usize,
    prefixes: &[Vec<u16>],
) -> Result<Option<usize>, EditError> {
    // One position-local categorizer for the previous unit and all prefixes.
    let words = state.char_categorizer(pos);
    let follows_word = |at| {
        Ok::<_, EditError>(
            words.category(&state.slice_doc(usize::saturating_sub(at, 1)..at)?)
                == CharCategory::Word,
        )
    };
    if !follows_word(pos)? {
        return Ok(Some(pos));
    }
    for prefix in prefixes {
        if let Some(from) = pos.checked_sub(prefix.len())
            && state.slice_doc(from..pos)? == *prefix
            && !follows_word(from)?
        {
            return Ok(Some(from));
        }
    }
    Ok(None)
}

fn probably_in_string(
    state: &EditorState,
    pos: usize,
    token: &[u16],
    prefixes: &[Vec<u16>],
    syntax: Option<&dyn CloseBracketSyntax>,
) -> Result<bool, EditError> {
    let Some(tree) = syntax else { return Ok(false) };
    let Some(mut node) = tree.resolve(pos, Some(Assoc::Before)) else {
        return Ok(false);
    };
    let max_prefix = prefixes.iter().map(Vec::len).max().unwrap_or(0);
    for _ in 0..5 {
        let range = tree.range(node);
        let end = range
            .end
            .min(range.start.saturating_add(token.len() + max_prefix));
        let start = state.slice_doc(range.start..end)?;
        if let Some(quote) = start.windows(token.len()).position(|units| units == token)
            && (quote == 0 || prefixes.iter().any(|prefix| prefix == &start[..quote]))
        {
            let mut first = tree.first_child(node);
            while let Some(child) = first {
                let child_range = tree.range(child);
                if child_range.start != range.start || child_range.len() <= token.len() + quote {
                    break;
                }
                if state.slice_doc(child_range.end - token.len()..child_range.end)? == token {
                    return Ok(false);
                }
                first = tree.first_child(child);
            }
            return Ok(true);
        }
        match tree.parent(node) {
            Some(parent) if range.end == pos => node = parent,
            _ => break,
        }
    }
    Ok(false)
}
