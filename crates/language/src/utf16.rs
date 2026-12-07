//! Headless folding, indentation, and bracket services in UTF-16 units.
//!
//! The context and service order follow CodeMirror Language 6.13.1. A
//! language or host can supply its current syntax. These queries do not parse.

use std::{
    collections::BTreeMap,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Assoc, EditError,
    utf16::{Change, ChangeSet, EditorState, Extension, Facet, Line, Text, count_column},
};

mod bracket_marks;
mod brackets;
mod fold;
mod indent_input;
pub mod parse_worker;

pub use crate::indent_service::{IndentDecision, IndentStyle};
pub use bracket_marks::{
    BracketMatchRender, BracketMatchingOptions, bracket_decorations, bracket_matching,
};
pub use brackets::{
    BracketConfig, BracketMatch, BracketSyntax, NumberBracketMatch, NumberBracketSyntax,
    bracket_near, bracket_syntax_provider, bracket_syntax_provider_with_number,
    has_number_bracket_provider, match_brackets, match_brackets_with, match_number_brackets,
    match_number_brackets_with,
};
pub use fold::{
    FOLD_GUTTER_CLASS, Fold, FoldCommand, FoldGutterConfig, FoldGutterMarker, FoldGutterProjection,
    FoldGutterRow, FoldGutterState, FoldMarkerFormatter, FoldSyntax, code_folding, fold_all,
    fold_code, fold_effect, fold_gutter, fold_gutter_projection, fold_gutter_projection_for_blocks,
    fold_json, fold_keymap, fold_service, fold_state, fold_syntax_provider, foldable,
    folded_ranges, plan_fold_gutter_click, toggle_fold, unfold_all, unfold_code, unfold_effect,
};
pub use indent_input::indent_on_input;

type Provider = Arc<dyn Fn(&IndentContext<'_>, usize) -> IndentDecision + Send + Sync>;
static SERVICES: LazyLock<Facet<Provider, Vec<Provider>>> = LazyLock::new(Facet::collect);

type SyntaxProvider = Arc<dyn Fn(&EditorState) -> Option<Arc<dyn IndentSyntax>> + Send + Sync>;
static SYNTAX: LazyLock<Facet<SyntaxProvider, Vec<SyntaxProvider>>> = LazyLock::new(Facet::collect);

/// Indentation and delimiter queries on a current lossless syntax snapshot.
pub trait IndentSyntax: Send + Sync {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize>;
    fn bracket_gap(&self, position: usize) -> Option<Range<usize>>;
}

/// Supply syntax for the default lossless indentation queries and commands.
/// Use the first provider that returns a snapshot. Regular indent services
/// still run before syntax rules.
pub fn indent_syntax_provider(
    provider: impl Fn(&EditorState) -> Option<Arc<dyn IndentSyntax>> + Send + Sync + 'static,
) -> Extension {
    SYNTAX.of(Arc::new(provider))
}

fn indent_syntax(state: &EditorState) -> Option<Arc<dyn IndentSyntax>> {
    state
        .facet(&SYNTAX)
        .expect("typed indentation syntax providers")
        .iter()
        .find_map(|provider| provider(state))
}

/// Query the attached tree without running regular indentation services.
/// Without a tree, return zero at the start of the document only.
pub fn syntax_indentation(context: &IndentContext<'_>, pos: usize) -> Option<usize> {
    match indent_syntax(context.state()) {
        Some(syntax) => syntax.indentation(context, pos),
        None => (pos == 0).then_some(0),
    }
}

/// Query the attached tree for matching delimiters around a position.
pub fn syntax_bracket_gap(state: &EditorState, pos: usize) -> Option<Range<usize>> {
    indent_syntax(state)?.bracket_gap(pos)
}

/// The first indentation style in extension precedence order wins. The
/// default is two spaces. Tab width comes from the lossless editor state.
pub static INDENT_UNIT: LazyLock<Facet<IndentStyle, IndentStyle>> = LazyLock::new(|| {
    Facet::define(
        |values: &[&IndentStyle]| {
            values
                .first()
                .map_or_else(IndentStyle::default, |value| **value)
        },
        |options| options.compare(PartialEq::eq),
    )
});

/// Run this service in extension order before the host syntax rule. Defer
/// to the next source, stop with no column, or supply a column.
pub fn indent_service(
    provider: impl Fn(&IndentContext<'_>, usize) -> IndentDecision + Send + Sync + 'static,
) -> Extension {
    SERVICES.of(Arc::new(provider))
}

/// Adjust a query without changing the document. Positions refer to the
/// original units. The override is consulted by the logical start of each
/// presented line, which can be the simulated break position.
#[derive(Clone, Copy, Default)]
pub struct IndentOptions<'a> {
    pub simulate_break: Option<usize>,
    pub simulate_double_break: bool,
    pub override_indentation: Option<&'a dyn Fn(usize) -> Option<usize>>,
}

/// Read original or simulated lines and their indentation in UTF-16 units.
pub struct IndentContext<'a> {
    state: &'a EditorState,
    options: IndentOptions<'a>,
    style: IndentStyle,
}

impl<'a> IndentContext<'a> {
    pub fn new(state: &'a EditorState, options: IndentOptions<'a>) -> Result<Self, EditError> {
        Ok(Self {
            state,
            options,
            style: *state.facet(&INDENT_UNIT)?,
        })
    }

    pub fn state(&self) -> &'a EditorState {
        self.state
    }

    pub fn options(&self) -> IndentOptions<'a> {
        self.options
    }

    /// Width of one configured indentation unit.
    pub fn unit(&self) -> usize {
        self.style.width(self.state.tab_size())
    }

    /// Render configured indentation as lossless units. A tab style uses
    /// spaces for the final partial tab.
    pub fn indent_string(&self, columns: usize) -> Vec<u16> {
        self.style
            .at_column(self.state.tab_size(), columns)
            .encode_utf16()
            .collect()
    }

    /// Return the simulated break, except at position zero. As in the pin,
    /// zero still affects line queries but this accessor treats it as absent.
    pub fn simulated_break(&self) -> Option<usize> {
        self.options.simulate_break.filter(|&at| at != 0)
    }

    /// Find the stored line containing `pos`, sliced if a break is simulated.
    /// At a single break use `bias` to choose the prefix or suffix. At a
    /// double break return an empty line at that position for either bias.
    /// The line number always refers to the original document.
    pub fn line_at(&self, pos: usize, bias: Assoc) -> Option<Line> {
        let mut line = self.state.text().line_at(pos)?;
        let Some(split) = self
            .options
            .simulate_break
            .filter(|at| (line.range.start..=line.range.end).contains(at))
        else {
            return Some(line);
        };
        if self.options.simulate_double_break && pos == split {
            line.range = split..split;
            line.text = Text::default();
        } else if split < pos || split == pos && bias == Assoc::After {
            line.text = line
                .text
                .slice(split - line.range.start..line.text.len())
                .ok()?;
            line.range.start = split;
        } else {
            line.text = line.text.slice(0..split - line.range.start).ok()?;
            line.range.end = split;
        }
        Some(line)
    }

    /// Return at most 100 units starting at `pos` in the presented line.
    /// The cutoff may be inside a surrogate pair.
    pub fn text_after_pos(&self, pos: usize, bias: Assoc) -> Option<Vec<u16>> {
        let line = self.line_at(pos, bias)?;
        let at = pos - line.range.start;
        Some(
            line.text
                .iter_units(at..at.saturating_add(100).min(line.text.len()))
                .ok()?
                .collect(),
        )
    }

    /// Return the tab-expanded column. A lower override than the actual
    /// indent can make the result negative for positions inside indentation.
    pub fn column(&self, pos: usize, bias: Assoc) -> Option<i128> {
        let line = self.line_at(pos, bias)?;
        let units = line.text.to_units();
        let column = self.count_column(&units, pos - line.range.start) as i128;
        Some(
            column
                + self.override_at(line.range.start).map_or(0, |ov| {
                    (ov as i128)
                        - (self.count_column(&units, whitespace_prefix(&line.text)) as i128)
                }),
        )
    }

    pub fn count_column(&self, units: &[u16], to: usize) -> usize {
        count_column(units, self.state.tab_size(), to)
    }

    /// Return the line's overridden or measured indentation.
    pub fn line_indent(&self, pos: usize, bias: Assoc) -> Option<usize> {
        let line = self.line_at(pos, bias)?;
        Some(self.override_at(line.range.start).unwrap_or_else(|| {
            self.count_column(&line.text.to_units(), whitespace_prefix(&line.text))
        }))
    }

    fn override_at(&self, start: usize) -> Option<usize> {
        (self.options.override_indentation?)(start)
    }
}

/// Run the configured services, then query the attached syntax when they defer.
/// Without a tree, return zero only at position zero.
pub fn get_indentation(
    context: &IndentContext<'_>,
    pos: usize,
) -> Result<Option<usize>, EditError> {
    get_indentation_with(context, pos, syntax_indentation)
}

/// Like [`get_indentation`], but invoke a host syntax rule after all
/// configured services defer. `None` from the rule means no known column.
pub fn get_indentation_with(
    context: &IndentContext<'_>,
    pos: usize,
    syntax: impl FnOnce(&IndentContext<'_>, usize) -> Option<usize>,
) -> Result<Option<usize>, EditError> {
    if pos > context.state.text().len() {
        return Err(EditError::InvalidRange);
    }
    for service in context.state.facet(&SERVICES)?.iter() {
        match service(context, pos) {
            IndentDecision::Defer => {}
            IndentDecision::Inherit => return Ok(None),
            IndentDecision::Column(col) => return Ok(Some(col)),
        }
    }
    Ok(syntax(context, pos))
}

/// Plan indentation for every stored line touched by the inclusive endpoints.
/// Later queries see indentation overrides from earlier replacements. A blank
/// line is cleared only if the service returns a column. This helper does not
/// check read-only; apply it only in an authorized edit.
pub fn indent_range(state: &EditorState, range: Range<usize>) -> Result<ChangeSet, EditError> {
    indent_range_with(state, range, syntax_indentation)
}

/// Like [`indent_range`], with a host syntax rule after configured services.
pub fn indent_range_with(
    state: &EditorState,
    range: Range<usize>,
    mut syntax: impl FnMut(&IndentContext<'_>, usize) -> Option<usize>,
) -> Result<ChangeSet, EditError> {
    let doc = state.text();
    if range.start > range.end || range.end > doc.len() {
        return Err(EditError::InvalidRange);
    }
    let mut changes = Vec::new();
    let mut updated = BTreeMap::new();
    let mut pos = range.start;
    while pos <= range.end {
        let line = doc.line_at(pos).ok_or(EditError::InvalidRange)?;
        let start = line.range.start;
        pos = line.range.end + 1;
        let lookup = |start| updated.get(&start).copied();
        let context = IndentContext::new(
            state,
            IndentOptions {
                override_indentation: Some(&lookup),
                ..IndentOptions::default()
            },
        )?;
        let Some(column) = get_indentation_with(&context, start, &mut syntax)? else {
            continue;
        };
        let prefix = whitespace_prefix(&line.text);
        let column = if prefix == line.text.len() { 0 } else { column };
        let desired = context.indent_string(column);
        if !line.text.iter_units(0..prefix)?.eq(desired.iter().copied()) {
            changes.push(Change::new(start..start + prefix, state.to_text(&desired)?));
            updated.insert(start, column);
        }
    }
    ChangeSet::of(doc.len(), changes)
}

/// Test a unit against the pinned editor's ECMAScript indentation whitespace.
pub fn is_indent_whitespace(unit: u16) -> bool {
    matches!(unit, 0x0009..=0x000d | 0x0020 | 0x00a0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

/// Number of initial indentation-whitespace units in a stored line.
pub fn whitespace_prefix(line: &Text) -> usize {
    line.iter_units(0..line.len())
        .expect("valid whole-line range")
        .take_while(|&unit| is_indent_whitespace(unit))
        .count()
}
