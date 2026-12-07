use std::{
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use codemirror_syntax::{TreeFragment, session::PhysicalFragments};

use crate::{
    Assoc, ConfigurationError, EditError, LanguageData,
    autocomplete::brackets::utf16::{CloseBracketData, CloseBracketSyntax},
    language::{
        HighlightSpan,
        fold::fold_on_line,
        lezer::{
            CLOSED_BY, ConfiguredHighlights, LrParseOutput, NodeProp, NodeType, PrefixBudget,
            SyntaxTree, select_unit_parent_in_tree,
            timed::{Timed, TimedLanguage},
            unit_quote_provider,
        },
        unit_language::{self, viewport::Revision},
        utf16::{
            BracketSyntax, FoldSyntax, IndentContext, IndentSyntax,
            bracket_syntax_provider_with_number, fold_syntax_provider, indent_syntax_provider,
            is_indent_whitespace,
        },
    },
    language_data::{JsonLanguage, NativeLanguage},
    utf16::{
        ChangeDesc, EditorState, Extension, Facet, StateContext, StateField, Text, TransactionPlan,
    },
};

use super::{
    CLOSE_BRACKETS, JsonNodeKind, Node, contains, fold_bounds, fold_inside, lr, node_path,
};

mod brackets;
mod indent;
mod viewport;

pub use brackets::{JsonUnitBracketHandle, UNIT_BRACKET_MATCHING_HANDLE};
pub(super) use indent::stock_lr_indent_rules;
pub use indent::{JsonUnitIndent, JsonUnitIndentContext, UNIT_INDENT};
pub use viewport::{
    JsonUnitClockScheduler, JsonUnitIdleClock, JsonUnitIdleStep, JsonUnitIdleWork,
    JsonUnitScheduler, JsonUnitViewport, JsonUnitViewportError,
};

pub(super) fn stock_indent_rules() -> [JsonUnitIndent; 2] {
    [
        indent::continued_indent(0x7d),
        indent::continued_indent(0x5d),
    ]
}

/// A configured fold rule for a lossless JSON node and its editor state.
pub type JsonUnitFold =
    Arc<dyn Fn(JsonUnitNode<'_>, &EditorState) -> Option<Range<usize>> + Send + Sync>;

/// The rule on a JSON node type. An explicit `None` removes the rule.
pub static UNIT_FOLD: LazyLock<NodeProp<Option<JsonUnitFold>>> = LazyLock::new(NodeProp::new);

/// A node in the current lossless JSON syntax. Ranges count UTF-16 units.
#[derive(Clone, Copy)]
pub struct JsonUnitNode<'a> {
    syntax: &'a JsonUnitSyntax,
    id: usize,
}

impl<'a> JsonUnitNode<'a> {
    pub fn node_type(self) -> &'a NodeType {
        self.syntax.row(self.id)
    }

    pub fn range(self) -> Range<usize> {
        self.syntax.nodes[self.id].range.clone()
    }

    pub fn parent(self) -> Option<Self> {
        Some(Self {
            id: self.syntax.nodes[self.id].parent?,
            ..self
        })
    }

    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.syntax.nodes[self.id]
            .children
            .iter()
            .map(move |&id| Self { id, ..self })
    }

    /// Fold from the opening child's end to the closing child's start.
    /// If the last child is an error, extend to the end of this node.
    pub fn fold_inside(self) -> Option<Range<usize>> {
        fold_inside(&self.syntax.nodes, self.id)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum JsonUnitMode {
    Direct,
    ColdViewport,
    StockViewport(crate::language::lezer::PrefixBudget),
}

impl JsonUnitMode {
    fn stock(&self) -> bool {
        matches!(self, Self::StockViewport(_))
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveJson {
    language: JsonLanguage,
    mode: JsonUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveJson, Option<ActiveJson>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveJson]| inputs.first().map(|value| (**value).clone()))
});

impl TimedLanguage for JsonLanguage {
    type Syntax = JsonUnitSyntax;
    type Job = super::JsonUnitParseJob;

    fn job(&self, units: Vec<u16>) -> Self::Job {
        self.unit_job(units)
    }

    fn snapshot(&self, text: &Text, out: LrParseOutput) -> Self::Syntax {
        JsonUnitSyntax::from_tree(self.clone(), text, out.tree, out.parsed_to, out.complete)
    }
}

struct Attachment {
    timed: Option<Arc<Timed<JsonLanguage>>>,
    active: ActiveJson,
    syntax: Option<Arc<JsonUnitSyntax>>,
    revision: Option<Arc<Revision>>,
    fragments: PhysicalFragments,
    // ParseContext can finish work without changing LanguageState.tree.
    private: std::sync::Mutex<viewport::Progress>,
}

impl Attachment {
    fn new(
        active: ActiveJson,
        text: &Text,
        revision: Option<(&JsonUnitSyntax, &ChangeDesc)>,
    ) -> Result<Arc<Self>, ConfigurationError> {
        if let JsonUnitMode::StockViewport(budget @ PrefixBudget::Timed(_)) = &active.mode {
            let timed = Timed::initial(active.language.clone(), text, budget)?;
            return Ok(Arc::new(Self {
                syntax: timed.ready(),
                timed: Some(timed),
                active,
                revision: Some(Arc::new(Revision::new(true))),
                fragments: PhysicalFragments::default(),
                private: Default::default(),
            }));
        }
        let (syntax, revision) = match active.mode {
            JsonUnitMode::Direct => {
                let syntax = JsonUnitSyntax::parse(active.language.clone(), text, revision)?;
                (Some(Arc::new(syntax)), None)
            }
            _ => (
                viewport::initial_prefix(&active, text)?,
                Some(Arc::new(Revision::default())),
            ),
        };
        Ok(Arc::new(Self {
            timed: None,
            active,
            private: Default::default(),
            fragments: syntax
                .as_ref()
                .map_or_else(PhysicalFragments::default, |s| {
                    PhysicalFragments::default().add_tree(s.tree.raw())
                }),
            syntax,
            revision,
        }))
    }
}

static SYNTAX: LazyLock<StateField<Option<Arc<Attachment>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active(state)?
                .map(|active| Attachment::new(active, state.text(), None))
                .transpose()
        },
        |previous: &Option<Arc<Attachment>>, update| {
            let state = update.state();
            let Some(active) = active(state)? else {
                return Ok(None);
            };
            let Some(previous) = previous
                .as_ref()
                .filter(|previous| previous.active == active)
            else {
                return Attachment::new(active, state.text(), None).map(Some);
            };
            if let Some(revision) = &previous.revision {
                return viewport::update(previous, revision, update).map(Some);
            }
            if update.changes().is_empty() {
                return Ok(Some(previous.clone()));
            }
            let old = previous.syntax.as_deref().expect("synchronous JSON syntax");
            Attachment::new(active, state.text(), Some((old, update.changes()))).map(Some)
        },
    )
});

fn active(state: &StateContext<'_>) -> Result<Option<ActiveJson>, ConfigurationError> {
    if unit_language::is_active(state, NativeLanguage::Json)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

fn attachment(state: &EditorState) -> Result<Option<Arc<Attachment>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(crate) fn install_json_utf16(
    language: JsonLanguage,
    metadata: Extension,
    mode: JsonUnitMode,
) -> Extension {
    static SERVICES: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            bracket_syntax_provider_with_number(
                |state| {
                    json_syntax_utf16(state)
                        .expect("resolved JSON unit syntax")
                        .map(|snapshot| snapshot as Arc<dyn BracketSyntax>)
                },
                |state| {
                    state
                        .field(&SYNTAX.reader())?
                        .as_ref()?
                        .syntax
                        .clone()
                        .map(|s| s as Arc<dyn crate::language::utf16::NumberBracketSyntax>)
                },
            ),
            fold_syntax_provider(|state| {
                json_syntax_utf16(state)
                    .expect("resolved JSON unit syntax")
                    .map(|snapshot| snapshot as Arc<dyn FoldSyntax>)
            }),
            indent_syntax_provider(|state| {
                json_syntax_utf16(state)
                    .expect("resolved JSON unit syntax")
                    .map(|snapshot| snapshot as Arc<dyn IndentSyntax>)
            }),
            unit_quote_provider(),
        ])
    });
    let input = |mode| {
        ACTIVE.of(ActiveJson {
            language: language.clone(),
            mode,
        })
    };
    Extension::group([
        unit_language::register_published(
            NativeLanguage::Json,
            &SYNTAX,
            |value| value.syntax.as_deref().map(JsonUnitSyntax::tree),
            input(mode),
            input(JsonUnitMode::Direct),
        ),
        metadata,
        SERVICES.clone(),
    ])
}

pub(super) fn stock_data() -> LanguageData {
    LanguageData::default()
        .with(
            "closeBrackets",
            CloseBracketData {
                brackets: Some(CLOSE_BRACKETS.map(|ch| vec![ch as u16]).into()),
                ..Default::default()
            },
        )
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

fn indent_on_input(prefix: &[u16]) -> bool {
    matches!(prefix.split_last(), Some((0x5d | 0x7d, rest)) if rest.iter().copied().all(is_indent_whitespace))
}

/// Parsed JSON syntax for one lossless editor snapshot.
/// All ranges and node endpoints count exact UTF-16 units.
pub struct JsonUnitSyntax {
    language: JsonLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
    nodes: Vec<Node>,
    highlights: OnceLock<ConfiguredHighlights>,
}

impl JsonUnitSyntax {
    fn parse(
        language: JsonLanguage,
        text: &Text,
        revision: Option<(&Self, &ChangeDesc)>,
    ) -> Result<Self, ConfigurationError> {
        let fragments = revision.map_or_else(Vec::new, |(old, changes)| {
            changes
                .gaps()
                .map(|(old_range, new_range)| TreeFragment {
                    tree: old.tree.raw(),
                    old_range,
                    new_range,
                })
                .collect()
        });
        let tree = language
            .parse_attachment_utf16(
                text,
                &fragments,
                revision.map(|(old, changes)| (&old.tree, &old.text, changes)),
            )
            .map_err(ConfigurationError::StrictSyntax)?;
        Ok(Self::from_tree(language, text, tree, text.len(), true))
    }

    fn from_tree(
        language: JsonLanguage,
        text: &Text,
        tree: SyntaxTree,
        parsed_to: usize,
        complete: bool,
    ) -> Self {
        let nodes = lr::nodes(&tree);
        Self {
            language,
            text: text.clone(),
            tree,
            parsed_to,
            complete,
            nodes,
            highlights: OnceLock::new(),
        }
    }

    pub fn language(&self) -> &JsonLanguage {
        &self.language
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }

    /// The last covered UTF-16 position. A partial tree can also contain
    /// nodes that touch this position but are not final.
    pub fn parsed_to(&self) -> usize {
        self.parsed_to
    }

    /// Whether the parser finished the entire document.
    pub fn complete(&self) -> bool {
        self.complete
    }

    fn covers(&self, upto: usize) -> bool {
        upto <= self.parsed_to && (upto < self.text.len() || self.complete)
    }

    fn coverage(&self) -> (usize, bool) {
        (self.parsed_to, self.complete)
    }

    /// Resolve configured highlight rules and clip spans to the unit range
    /// and to available syntax. A token can extend past `parsed_to`.
    /// Reject reversed or out-of-document bounds.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        if range.start > range.end || range.end > self.text.len() {
            return None;
        }
        let cache = self
            .highlights
            .get_or_init(|| ConfiguredHighlights::build(self.tree.root()));
        Some(cache.clipped(range))
    }

    fn row(&self, id: usize) -> &NodeType {
        self.tree
            .configured_node_types()
            .and_then(|rows| rows.get(lr::term(self.nodes[id].kind)))
            .expect("configured JSON unit node type")
    }

    fn unit_node(&self, id: usize) -> JsonUnitNode<'_> {
        JsonUnitNode { syntax: self, id }
    }

    /// Ask the stock JSON fold strategies about a line in this tree.
    /// Use [`crate::language::utf16::foldable`] to run configured rules.
    pub fn stock_foldable(&self, line: Range<usize>) -> Option<Range<usize>> {
        self.fold_on_line(line, |node| fold_bounds(&self.nodes, node.id))
    }

    fn fold_on_line<'a>(
        &'a self,
        line: Range<usize>,
        rule: impl FnMut(JsonUnitNode<'a>) -> Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        if line.start > line.end || line.end > self.tree.root().range().end {
            return None;
        }
        let inner = self.unit_node(self.resolve(line.end, Some(Assoc::After))?);
        fold_on_line(
            std::iter::successors(Some(inner), |node| node.parent()),
            line,
            JsonUnitNode::range,
            rule,
        )
    }

    fn base_indent(&self, cx: &IndentContext<'_>, start: usize) -> Option<usize> {
        let mut reference = self.text.line_at(start)?.range.start;
        loop {
            let mut node = self.resolve(reference, None)?;
            while let Some(parent) = self
                .parent(node)
                .filter(|&parent| self.nodes[parent].range.start == self.nodes[node].range.start)
            {
                node = parent;
            }
            let range = &self.nodes[node].range;
            if range.end > start || range.start >= reference {
                return cx.line_indent(reference, Assoc::After);
            }
            reference = self.text.line_at(range.start)?.range.start;
        }
    }

    fn unfinished_before(&self, mut node: usize, position: usize) -> usize {
        let children = &self.nodes[node].children;
        let before = children.partition_point(|&id| self.nodes[id].range.start < position);
        let mut scan = before.checked_sub(1).map(|i| children[i]);
        while let Some(id) = scan {
            let data = &self.nodes[id];
            let mut children = data.children.iter().rev().copied();
            let Some(last) = children
                .next()
                .filter(|&last| self.nodes[last].range.end == data.range.end)
            else {
                break;
            };
            if self.nodes[last].kind == JsonNodeKind::Error && self.nodes[last].range.is_empty() {
                node = id;
                scan = children.next();
            } else {
                scan = Some(last);
            }
        }
        node
    }
}

impl CloseBracketSyntax for JsonUnitSyntax {
    fn resolve(&self, position: usize, side: Option<Assoc>) -> Option<usize> {
        (position <= self.tree.root().range().end).then_some(())?;
        node_path(&self.nodes, position, |node| contains(node, position, side)).last()
    }

    fn range(&self, node: usize) -> Range<usize> {
        self.nodes[node].range.clone()
    }

    fn parent(&self, node: usize) -> Option<usize> {
        self.nodes[node].parent
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        self.nodes[node].children.first().copied()
    }
}

/// Read synchronous or published lossless syntax, if JSON is active.
pub fn json_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<JsonUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}

/// Expand each selection to its next non-root JSON syntax node. The edit
/// changes only the selection and requests that the host reveal it.
pub fn select_json_parent_syntax_utf16(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    let Some(syntax) = json_syntax_utf16(state)? else {
        return Ok(None);
    };
    select_unit_parent_in_tree(state, syntax.tree())
}

impl FoldSyntax for JsonUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        self.fold_on_line(line, |node| {
            let tree_end = self.tree.root().range().end;
            let unfinished = node.children().next_back().is_some_and(|last| {
                last.range().end == node.range().end && last.node_type().is_error()
            });
            if tree_end < self.text.len() && unfinished && node.range().end + 50 >= tree_end {
                return None;
            }
            let fold = node.node_type().prop(&UNIT_FOLD)?.as_ref()?;
            fold(node, state).filter(|range| range.end <= self.text.len())
        })
    }
}

impl IndentSyntax for JsonUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        let outer = self.resolve(position, None)?;
        let inner = self.unfinished_before(outer, position);
        indent::indent_from(Some(self.unit_node(inner)), context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        let node = self.resolve(position, None)?;
        let mut children = self.nodes[node].children.iter().map(|&id| &self.nodes[id]);
        let before = children
            .clone()
            .rev()
            .find(|child| child.range.start < position)?;
        let after = children.find(|child| child.range.end > position)?;
        let gap = before.range.end..after.range.start;
        let rows = self.tree.configured_node_types()?;
        let closers = rows.get(lr::term(before.kind))?.prop(&CLOSED_BY)?;
        (gap.start <= position
            && position <= gap.end
            && closers.iter().any(|name| name == after.kind.name()))
        .then_some(gap)
    }
}
