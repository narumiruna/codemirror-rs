//! Lossless comment plans for CodeMirror Commands 6.11.2.

use std::{ops::Range, sync::Arc};

use codemirror_language::utf16::{is_indent_whitespace, whitespace_prefix};
use codemirror_state::{
    Assoc, EditError,
    utf16::{
        Change, ChangeSet, EditorState, Extension, LanguageData, Line, StateContext, Text,
        TransactionPlan, language_data_provider,
    },
};

pub use crate::{CommentMode, CommentStyle};

/// Comment markers in lossless UTF-16 units.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CommentTokens {
    /// Line prefix. Empty values disable line comments.
    pub line: Option<Vec<u16>>,
    /// Opening and closing tokens. A present pair can contain empty markers.
    pub block: Option<(Vec<u16>, Vec<u16>)>,
}

type Tokens = Option<Arc<CommentTokens>>;

/// Register the `commentTokens` language datum. Commands query the
/// following side and use the first typed result, even if it has no markers.
pub fn comment_tokens(
    provider: impl Fn(&StateContext<'_>, usize) -> Option<Arc<CommentTokens>> + Send + Sync + 'static,
) -> Extension {
    language_data_provider(move |state, at, _| {
        provider(state, at)
            .map(|tokens| Arc::new(LanguageData::default().with_shared("commentTokens", tokens)))
            .into_iter()
            .collect()
    })
}

/// Plan a comment command using the installed language providers.
pub fn comment_with_language_data(
    state: &EditorState,
    mode: CommentMode,
    style: CommentStyle,
) -> Result<Option<TransactionPlan>, EditError> {
    comment_impl(state, mode, style, |pos| {
        Ok(state
            .language_data_objects(pos, Assoc::After)?
            .iter()
            .find_map(|record| record.get_shared::<CommentTokens>("commentTokens")))
    })
}

/// Plan comment insertion, removal, or toggling using a custom provider.
/// A missing token on the first line skips that range for line comments.
/// Block comments require tokens for every range. Offsets are UTF-16 units.
/// Prefer-line mode probes the main starting line even in a read-only state,
/// then chooses line comments or block comments by line. Other modes do not
/// query a read-only document. No plan scrolls or sets a user event.
///
/// Insert the marker string using the state's separator. Block detection
/// searches 50 logical units at the edges, then uses the rendered slice
/// lengths as CodeMirror does. Expanding separators can shift removal
/// positions. An invalid removal range returns [`EditError::InvalidRange`].
pub fn comment(
    state: &EditorState,
    mode: CommentMode,
    style: CommentStyle,
    mut tokens_at: impl FnMut(usize) -> Option<Arc<CommentTokens>>,
) -> Result<Option<TransactionPlan>, EditError> {
    comment_impl(state, mode, style, |pos| Ok(tokens_at(pos)))
}

fn comment_impl(
    state: &EditorState,
    mode: CommentMode,
    mut style: CommentStyle,
    mut tokens_at: impl FnMut(usize) -> Result<Tokens, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    if style == CommentStyle::PreferLine {
        let line = state
            .text()
            .line_at(state.selection().main().from())
            .ok_or(EditError::InvalidSelection)?;
        let Some(tokens) = tokens_at(line.range.start)? else {
            return Ok(None);
        };
        style = if line_token(&tokens).is_some() {
            CommentStyle::Line
        } else if block_tokens(&tokens).is_some() {
            CommentStyle::BlockByLine
        } else {
            return Ok(None);
        };
    }
    if state.read_only() {
        return Ok(None);
    }
    match style {
        CommentStyle::Line => line_comment(state, mode, tokens_at),
        _ => block_comment(state, mode, style == CommentStyle::BlockByLine, tokens_at),
    }
}

fn line_token(tokens: &CommentTokens) -> Option<&[u16]> {
    tokens.line.as_deref().filter(|line| !line.is_empty())
}

fn block_tokens(tokens: &CommentTokens) -> Option<(&[u16], &[u16])> {
    let (open, close) = tokens.block.as_ref()?;
    Some((open.as_slice(), close.as_slice()))
}

struct LineComment {
    line: Line,
    tokens: Arc<CommentTokens>,
    comment: Option<usize>,
    indent: usize,
    single: bool,
}

impl LineComment {
    fn token(&self) -> &[u16] {
        line_token(&self.tokens).expect("checked line token")
    }

    fn empty(&self) -> bool {
        self.indent == self.line.text.len()
    }
}

fn line_comment(
    state: &EditorState,
    mode: CommentMode,
    mut tokens_at: impl FnMut(usize) -> Result<Tokens, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let text = state.text();
    let mut lines = Vec::<LineComment>::new();
    for range in state.selection().ranges() {
        // The line loop never queries a token when mapped endpoints cross.
        if range.from() > range.to() {
            continue;
        }
        let first = text
            .line_at(range.from())
            .ok_or(EditError::InvalidSelection)?;
        let Some(tokens) = tokens_at(first.range.start)? else {
            continue;
        };
        let Some(token) = line_token(&tokens) else {
            continue;
        };
        let start_index = lines.len();
        let mut pos = range.from();
        let mut min = None::<usize>;
        while pos <= range.to() {
            let line = text.line_at(pos).ok_or(EditError::InvalidSelection)?;
            let start = line.range.start;
            pos = line.range.end + 1;
            if lines
                .last()
                .is_some_and(|prior| prior.line.range.start >= start)
                || !range.is_empty() && range.to() == start
            {
                continue;
            }
            let indent = whitespace_prefix(&line.text);
            let matches = has_at(&line.text, indent, token)?;
            if indent < line.text.len() {
                min = Some(min.map_or(indent, |low| low.min(indent)));
            }
            lines.push(LineComment {
                line,
                tokens: tokens.clone(),
                comment: matches.then_some(indent),
                indent,
                single: false,
            });
        }
        let added = &mut lines[start_index..];
        if let Some(min) = min {
            for line in added.iter_mut().filter(|line| !line.empty()) {
                line.indent = min;
            }
        }
        if let [line] = added {
            line.single = true;
        }
    }
    let eligible = |line: &&LineComment| !line.empty() || line.single;
    if mode != CommentMode::Uncomment
        && lines
            .iter()
            .filter(eligible)
            .any(|line| line.comment.is_none())
    {
        let changes = lines
            .iter()
            .filter(eligible)
            .map(|line| {
                let at = line.line.range.start + line.indent;
                let mut units = line.token().to_vec();
                units.push(u16::from(b' '));
                Ok(Change::new(at..at, state.to_text(&units)?))
            })
            .collect::<Result<Vec<_>, EditError>>()?;
        let changes = ChangeSet::of(text.len(), changes)?;
        let selection = state.selection().map(&changes, Assoc::After)?;
        return Ok(Some(TransactionPlan {
            selection: Some(selection),
            ..TransactionPlan::new(changes)
        }));
    }
    if mode == CommentMode::Comment {
        return Ok(None);
    }
    let mut changes = Vec::new();
    for line in lines {
        let Some(start) = line.comment else { continue };
        let mut end = start + line.token().len();
        if has_at(&line.line.text, end, &[u16::from(b' ')])? {
            end += 1;
        }
        let base = line.line.range.start;
        changes.push(Change::new(base + start..base + end, Text::default()));
    }
    plan(state, changes)
}

fn has_at(text: &Text, at: usize, token: &[u16]) -> Result<bool, EditError> {
    let end = at
        .checked_add(token.len())
        .ok_or(EditError::LengthOverflow)?;
    Ok(end <= text.len() && text.iter_units(at..end)?.eq(token.iter().copied()))
}

fn by_line_ranges(state: &EditorState) -> Result<Vec<Range<usize>>, EditError> {
    let text = state.text();
    let mut ranges = Vec::<Range<usize>>::new();
    for range in state.selection().ranges() {
        let first = text
            .line_at(range.from())
            .ok_or(EditError::InvalidSelection)?;
        let mut last = text
            .line_at(range.to().max(first.range.start))
            .ok_or(EditError::InvalidSelection)?;
        if last.range.start > first.range.start && last.range.start == range.to() {
            last = text
                .line_at(range.to() - 1)
                .ok_or(EditError::InvalidSelection)?;
        }
        if let Some(previous) = ranges.last_mut()
            && previous.end > first.range.start
        {
            previous.end = last.range.end;
        } else {
            ranges.push(first.range.start + whitespace_prefix(&first.text)..last.range.end);
        }
    }
    Ok(ranges)
}

fn block_comment(
    state: &EditorState,
    mode: CommentMode,
    by_line: bool,
    mut tokens_at: impl FnMut(usize) -> Result<Tokens, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let ranges = if by_line {
        by_line_ranges(state)?
    } else {
        state
            .selection()
            .ranges()
            .iter()
            .map(|range| range.from()..range.to())
            .collect()
    };
    let tokens: Vec<_> = ranges
        .iter()
        .map(|range| tokens_at(range.start))
        .collect::<Result<_, _>>()?;
    let Some(tokens) = tokens
        .iter()
        .map(|data| block_tokens(data.as_ref()?.as_ref()))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let comments = ranges
        .iter()
        .zip(&tokens)
        .map(|(range, &(open, close))| find_block(state, range, open, close))
        .collect::<Result<Vec<_>, _>>()?;
    let mut changes = Vec::new();
    if mode != CommentMode::Uncomment && comments.iter().any(Option::is_none) {
        for ((range, (open, close)), comment) in ranges.into_iter().zip(tokens).zip(comments) {
            if comment.is_some() {
                continue;
            }
            let first: Vec<_> = open.iter().copied().chain([u16::from(b' ')]).collect();
            let last: Vec<_> = [u16::from(b' ')]
                .into_iter()
                .chain(close.iter().copied())
                .collect();
            changes.push(Change::new(
                range.start..range.start,
                state.to_text(&first)?,
            ));
            changes.push(Change::new(range.end..range.end, state.to_text(&last)?));
        }
    } else if mode != CommentMode::Comment {
        for markers in comments.into_iter().flatten() {
            for range in markers {
                let start = usize::try_from(range.start).map_err(|_| EditError::InvalidRange)?;
                let end = usize::try_from(range.end).map_err(|_| EditError::InvalidRange)?;
                changes.push(Change::new(start..end, Text::default()));
            }
        }
    }
    plan(state, changes)
}

const SEARCH_MARGIN: usize = 50;

fn find_block(
    state: &EditorState,
    range: &Range<usize>,
    open: &[u16],
    close: &[u16],
) -> Result<Option<[Range<i128>; 2]>, EditError> {
    let length = state.text().len() as i128;
    find_block_with(
        range.start as i128,
        range.end as i128,
        open,
        close,
        |from, to| {
            state.slice_doc(from.clamp(0, length) as usize..to.max(from).clamp(0, length) as usize)
        },
    )
}

pub(super) fn find_block_with(
    from: i128,
    to: i128,
    open: &[u16],
    close: &[u16],
    mut slice: impl FnMut(i128, i128) -> Result<Vec<u16>, EditError>,
) -> Result<Option<[Range<i128>; 2]>, EditError> {
    let margin = SEARCH_MARGIN as i128;
    let before = slice(from - margin, from)?;
    let after = slice(to, to + margin)?;
    let lead = trailing_space(&before);
    let trail = leading_space(&after);
    if before[..before.len() - lead].ends_with(open) && after[trail..].starts_with(close) {
        let left = from - lead as i128;
        let right = to + trail as i128;
        return Ok(Some(removal(
            left,
            right,
            lead > 0,
            trail > 0,
            open.len(),
            close.len(),
        )));
    }
    let short = to - from <= margin * 2;
    let start_text = slice(from, if short { to } else { from + margin })?;
    let end = if short {
        None
    } else {
        Some(slice(to - margin, to)?)
    };
    let end_text = end.as_deref().unwrap_or(&start_text);
    let lead = leading_space(&start_text);
    let trail = trailing_space(end_text);
    if start_text[lead..].starts_with(open) && end_text[..end_text.len() - trail].ends_with(close) {
        let left = from + lead as i128 + open.len() as i128;
        let end_at = end_text.len() - trail - close.len();
        let right = to - trail as i128 - close.len() as i128;
        let left_margin = start_text
            .get(lead + open.len())
            .is_some_and(|&u| is_indent_whitespace(u));
        let right_margin = end_at
            .checked_sub(1)
            .is_some_and(|at| is_indent_whitespace(end_text[at]));
        return Ok(Some(removal(
            left,
            right,
            left_margin,
            right_margin,
            open.len(),
            close.len(),
        )));
    }
    Ok(None)
}

// Rendered whitespace may be wider than the original document. Defer the
// range check until a detected comment is actually removed.
fn removal(
    left: i128,
    right: i128,
    left_space: bool,
    right_space: bool,
    open: usize,
    close: usize,
) -> [Range<i128>; 2] {
    [
        left - open as i128..left + i128::from(left_space),
        right - i128::from(right_space)..right + close as i128,
    ]
}

fn leading_space(units: &[u16]) -> usize {
    units
        .iter()
        .take_while(|&&unit| is_indent_whitespace(unit))
        .count()
}

fn trailing_space(units: &[u16]) -> usize {
    units
        .iter()
        .rev()
        .take_while(|&&unit| is_indent_whitespace(unit))
        .count()
}

fn plan(state: &EditorState, changes: Vec<Change>) -> Result<Option<TransactionPlan>, EditError> {
    if changes.is_empty() {
        return Ok(None);
    }
    Ok(Some(TransactionPlan::new(ChangeSet::of(
        state.text().len(),
        changes,
    )?)))
}
