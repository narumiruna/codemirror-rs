use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorState, Extension, Facet, numeric},
};

const DEFAULT_BRACKETS: &[u16] = &[40, 41, 91, 93, 123, 125];
const DEFAULT_DISTANCE: usize = 10_000;

/// Options for the lossless plain-text bracket scan. Pairs are consecutive
/// UTF-16 units, so two halves of a supplementary scalar can form one pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BracketConfig<'a> {
    /// An empty list requests the stock brackets, `()[]{}`.
    pub brackets: &'a [u16],
    /// Maximum distance to start a new text chunk. Zero requests the stock
    /// 10,000-unit limit. A chunk already entered is scanned to its end.
    pub max_scan_distance: usize,
    /// Let [`bracket_near`] check after-caret positions if neither preceding
    /// check finds a bracket.
    pub after_cursor: bool,
}

impl Default for BracketConfig<'_> {
    fn default() -> Self {
        Self {
            brackets: DEFAULT_BRACKETS,
            max_scan_distance: DEFAULT_DISTANCE,
            after_cursor: true,
        }
    }
}

/// One bracket and, if found, its partner. Ranges use original UTF-16 units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BracketMatch {
    pub start: Range<usize>,
    pub end: Option<Range<usize>>,
    pub matched: bool,
}

/// Match bracket tokens on a current lossless syntax snapshot.
pub trait BracketSyntax: Send + Sync {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        direction: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError>;
}

mod number;
pub use number::{
    NumberBracketMatch, NumberBracketSyntax, match_number_brackets, match_number_brackets_with,
};
type Provider<S, B> = Arc<dyn Fn(&S) -> Option<Arc<B>> + Send + Sync>;
#[derive(Clone)]
struct SyntaxProvider {
    checked: Provider<EditorState, dyn BracketSyntax>,
    number: Option<Provider<numeric::EditorState, dyn NumberBracketSyntax>>,
}
static SYNTAX: LazyLock<Facet<SyntaxProvider, Vec<SyntaxProvider>>> = LazyLock::new(Facet::collect);

/// Whether syntax providers are installed. This does not invoke a provider
/// or imply that it has a reader for Number coordinates.
pub fn has_number_bracket_provider(state: &numeric::EditorState) -> Result<bool, EditError> {
    Ok(!state.facet(&SYNTAX)?.is_empty())
}

/// Supply current syntax for bracket queries. Use the first available snapshot.
pub fn bracket_syntax_provider(
    provider: impl Fn(&EditorState) -> Option<Arc<dyn BracketSyntax>> + Send + Sync + 'static,
) -> Extension {
    SYNTAX.of(SyntaxProvider {
        checked: Arc::new(provider),
        number: None,
    })
}

/// Install checked and Number readers of the same published syntax field.
/// Both readers have the same precedence; a checked-only override is not bypassed.
pub fn bracket_syntax_provider_with_number(
    checked: impl Fn(&EditorState) -> Option<Arc<dyn BracketSyntax>> + Send + Sync + 'static,
    number: impl Fn(&numeric::EditorState) -> Option<Arc<dyn NumberBracketSyntax>>
    + Send
    + Sync
    + 'static,
) -> Extension {
    SYNTAX.of(SyntaxProvider {
        checked: Arc::new(checked),
        number: Some(Arc::new(number)),
    })
}

/// Match at `pos` when moving forward (`Assoc::After`), or immediately
/// before `pos` when moving backward. Use installed syntax if available.
/// Without syntax, scan plain text. `None` means no start bracket or a
/// distance cutoff.
pub fn match_brackets(
    state: &EditorState,
    pos: usize,
    direction: Assoc,
    config: BracketConfig<'_>,
) -> Result<Option<BracketMatch>, EditError> {
    if pos > state.text().len() {
        return Ok(None);
    }
    if let Some(syntax) = state
        .facet(&SYNTAX)?
        .iter()
        .find_map(|provider| (provider.checked)(state))
    {
        return syntax.match_brackets(state, pos, direction, config);
    }
    match_brackets_with(state, pos, direction, config, |_| true)
}

/// Like [`match_brackets`], but call `accept` on each candidate position.
/// Use a host syntax snapshot to accept only tokens of the starting type.
/// This is the character fallback, not syntax-node pairing or handle lookup.
/// The start candidate is tested by `accept` too.
pub fn match_brackets_with(
    state: &EditorState,
    pos: usize,
    direction: Assoc,
    config: BracketConfig<'_>,
    mut accept: impl FnMut(usize) -> bool,
) -> Result<Option<BracketMatch>, EditError> {
    let doc = state.text();
    if pos > doc.len() {
        return Ok(None);
    }
    let forward = direction == Assoc::After;
    let start = if forward {
        (pos < doc.len()).then_some(pos)
    } else {
        pos.checked_sub(1)
    };
    let Some(start) = start else { return Ok(None) };
    let brackets = if config.brackets.is_empty() {
        DEFAULT_BRACKETS
    } else {
        config.brackets
    };
    let distance_limit = if config.max_scan_distance == 0 {
        DEFAULT_DISTANCE
    } else {
        config.max_scan_distance
    };
    let start_range = start..start + 1;
    let start_ch = state.slice_doc(start_range.clone())?;
    let Some(index) = brackets
        .windows(start_ch.len())
        .position(|pair| pair == start_ch)
    else {
        return Ok(None);
    };
    let is_opening = |idx: usize| idx.is_multiple_of(2) == forward;
    if !is_opening(index) {
        return Ok(None);
    }
    let mut depth = 0i128;
    let mut distance = 0;
    let far = if forward { doc.len() } else { 0 };
    let chunks = doc.cursor_range(pos, far).ok_or(EditError::InvalidRange)?;
    for chunk in chunks {
        if distance > distance_limit {
            return Ok(None);
        }
        let base = if forward {
            pos + distance
        } else {
            pos - distance - chunk.len()
        };
        let len = chunk.len();
        let units = chunk.to_units();
        for step in 0..len {
            let local = if forward { step } else { len - 1 - step };
            let at = base + local;
            let Some(found) = brackets
                .iter()
                .position(|&candidate| candidate == units[local])
            else {
                continue;
            };
            if !accept(at) {
                continue;
            }
            if is_opening(found) {
                depth += 1;
            } else if depth == 1 {
                return Ok(Some(BracketMatch {
                    start: start_range,
                    end: Some(at..at + 1),
                    matched: found / 2 == index / 2,
                }));
            } else {
                depth -= 1;
            }
        }
        distance += len;
    }
    Ok(Some(BracketMatch {
        start: start_range,
        end: None,
        matched: false,
    }))
}

/// Find the first bracket at the selection head. Prefer the two
/// preceding checks, then the following checks if enabled by the config.
/// Return a mismatch as soon as a check finds one, just like the view's
/// bracket highlighter. This query does not create decorations.
pub fn bracket_near(
    state: &EditorState,
    head: usize,
    config: BracketConfig<'_>,
) -> Result<Option<BracketMatch>, EditError> {
    let positions = [
        (Some(head), Assoc::Before),
        (head.checked_sub(1), Assoc::After),
        (config.after_cursor.then_some(head), Assoc::After),
        (
            (config.after_cursor && head < state.text().len()).then(|| head + 1),
            Assoc::Before,
        ),
    ];
    if head > state.text().len() {
        return Ok(None);
    }
    for (position, direction) in positions {
        if let Some(at) = position
            && let Some(found) = match_brackets(state, at, direction, config)?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}
