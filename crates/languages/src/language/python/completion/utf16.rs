//! Lossless source queries from `@codemirror/lang-python` 6.2.1.
//! Queries use published syntax, including typed Python code in Markdown.
//! They do not parse or convert text to bytes. A direct call does not require
//! registration. Different recovery trees can change the results.
//! See `docs/licenses/codemirror-lang-python.txt`.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};

use crate::{
    Assoc, ConfigurationError, EditError, LanguageData,
    autocomplete::{
        snippet::utf16::apply_snippet_completion,
        utf16::{
            Completion, CompletionSource, CompletionSourceResult, CompletionValidity, ListSource,
            PickedCompletion, apply_completion,
        },
    },
    language::{
        lezer::SyntaxNode,
        markdown::{MarkdownUnitNode, MarkdownUnitSyntax, markdown_syntax_utf16},
        python::python_language,
        unit_language::{self, UnitSyntax},
        utf16::IndentContext,
    },
    utf16::{EditorState, Extension, PreparedTransaction, Text},
};

use super::{
    PythonSnippet, SNIPPETS, globals,
    scope::{collect_scope, scope_node, suppressed},
};

/// Attach the stock Python parser and its local and global sources, in that
/// order, as in `python()`. Use [`super::super::PythonLanguage::utf16_extension`]
/// for the parser alone. Read installed sources with
/// [`crate::autocomplete::utf16::completion_sources_at`] and accept their picks
/// with [`apply_python_completion`]. This does not install a session or popup.
pub fn python_extension() -> Extension {
    Extension::group([
        python_language().utf16_extension(),
        python_completion_support(),
    ])
}

/// Register the stock sources on the Python data facet without installing a
/// parser. Use with a standalone Python parser or a Markdown code parser
/// that uses the stock Python facet. A parser alone does not register either
/// source. Each install creates two rows with the same shared identities.
pub fn python_completion_support() -> Extension {
    Extension::group(
        [local_completion_source(), global_completion_source()].map(|source| {
            python_language()
                .utf16_data(LanguageData::default().with("autocomplete", source.clone()))
        }),
    )
}

/// Get the shared built-ins and snippet source. Match an ASCII word suffix
/// within the last 250 units of the current stored line. A string, comment, or
/// property node anywhere on the left-biased path to the root blocks it.
pub fn global_completion_source() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> = LazyLock::new(|| {
        let fixed = ListSource::new(
            globals::entries()
                .map(|(label, kind, snippet)| {
                    let mut picked = option(
                        label.encode_utf16().collect(),
                        kind,
                        snippet.map(|snippet| snippet.detail),
                    );
                    picked.snippet = snippet.map(|snippet| Arc::new(snippet.snippet()));
                    Arc::new(picked)
                })
                .collect(),
        )
        .into_source();
        Arc::new(move |state, position, explicit| {
            if position > state.text().len() {
                return Ok(None);
            }
            let syntax = CompletionSyntax::read(state)?;
            if let Some((root, _)) = syntax.tree_before(position) {
                for (_, node) in resolve_left(root, position).into_iter().rev() {
                    if suppressed(node.name()) {
                        return Ok(None);
                    }
                    if node.node_type().is_some_and(|row| row.is_top()) {
                        break;
                    }
                }
            } else if syntax
                .outer_path(position)
                .any(|node| suppressed(node.kind().name()))
            {
                return Ok(None);
            }
            fixed(state, position, explicit)
        })
    });
    &SOURCE
}

/// Get the shared local source. It checks only the innermost node for
/// shielding, then walks from the nearest scope to the outermost. This is a
/// syntax scan, not name resolution: it includes later names and duplicates.
pub fn local_completion_source() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> = LazyLock::new(|| Arc::new(complete_local));
    &SOURCE
}

/// Prepare a pick of a Python option. Use the snippet action for an item
/// with stock snippet metadata, or the shared string apply for any other item.
/// Supply the current replacement range in units. The caller checks session
/// eligibility. On a read-only state this returns `None`.
pub fn apply_python_completion<'a>(
    state: &'a EditorState,
    range: Range<usize>,
    item: &PickedCompletion,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    let Some(snippet) = python_completion_snippet(item) else {
        return apply_completion(state, range, &item.as_completion());
    };
    let indent = IndentContext::new(state, Default::default())?;
    apply_snippet_completion(
        state,
        &snippet.snippet(),
        range,
        &indent.indent_string(indent.unit()),
        item,
    )
}

/// Find the action for an option from the global source. Detail distinguishes
/// the two `if` snippets. The registered source also sets the typed action.
pub fn python_completion_snippet(item: &PickedCompletion) -> Option<&'static PythonSnippet> {
    let is = |units: &[u16], text: &str| units.iter().copied().eq(text.encode_utf16());
    if !is(item.kind.as_deref()?, "keyword") {
        return None;
    }
    let detail = item.detail.as_deref()?;
    SNIPPETS
        .iter()
        .find(|snippet| is(&item.label, snippet.label) && is(detail, snippet.detail))
}

enum CompletionSyntax {
    Native(UnitSyntax),
    Markdown(Arc<MarkdownUnitSyntax>),
    Empty,
}

impl CompletionSyntax {
    fn read(state: &EditorState) -> Result<Self, ConfigurationError> {
        if let Some(syntax) = unit_language::syntax(state)? {
            Ok(Self::Native(syntax))
        } else {
            Ok(markdown_syntax_utf16(state)?.map_or(Self::Empty, Self::Markdown))
        }
    }

    fn tree_before(&self, position: usize) -> Option<(SyntaxNode<'_>, Option<&LocalScopes>)> {
        match self {
            Self::Native(UnitSyntax::Python(syntax)) => {
                Some((syntax.tree().root(), Some(&syntax.local_scopes)))
            }
            Self::Native(syntax) => Some((syntax.tree().root(), None)),
            Self::Markdown(syntax) => {
                // Resolve syntax on the preceding side. Unlike the data facet,
                // this does not enter a disjoint code range at its start.
                let code = syntax.code_content_at(position, Some(Assoc::Before))?;
                Some((code.root_in_source(), Some(code.python_scopes()?)))
            }
            Self::Empty => None,
        }
    }

    fn outer_path(&self, position: usize) -> impl Iterator<Item = MarkdownUnitNode<'_>> {
        match self {
            Self::Markdown(syntax) => Some(syntax),
            _ => None,
        }
        .into_iter()
        .flat_map(move |syntax| syntax.node_path(position, Assoc::Before))
    }
}

fn resolve_left(mut parent: SyntaxNode<'_>, position: usize) -> Vec<(usize, SyntaxNode<'_>)> {
    let mut path = vec![(0, parent)];
    while let Some((index, child)) = parent.children().enumerate().find(|(_, node)| {
        let range = node.range();
        range.start < position && position <= range.end
    }) {
        path.push((index, child));
        parent = child;
    }
    path
}

fn complete_local(
    state: &EditorState,
    position: usize,
    explicit: bool,
) -> Result<Option<CompletionSourceResult>, EditError> {
    if position > state.text().len() {
        return Ok(None);
    }
    let syntax = CompletionSyntax::read(state)?;
    let tree = syntax.tree_before(position);
    let path = tree.map_or_else(Vec::new, |(root, _)| resolve_left(root, position));
    let inner = path
        .last()
        .map(|(_, node)| (node.name(), node.range()))
        .or_else(|| {
            syntax
                .outer_path(position)
                .last()
                .map(|node| (node.kind().name(), node.range()))
        });
    let mut from = None;
    if let Some((name, range)) = inner {
        if suppressed(name) {
            return Ok(None);
        }
        // The short-node test uses the entire node, with stored breaks rendered
        // using the state's separator. Only a VariableName bypasses this test.
        if name == "VariableName"
            || (range.len() < 20 && identifier(&state.slice_doc(range.clone())?))
        {
            from = Some(range.start);
        }
    }
    let Some(from) = from.or_else(|| explicit.then_some(position)) else {
        return Ok(None);
    };
    let mut key: Vec<_> = path.iter().map(|(index, _)| *index).collect();
    let mut options = Vec::new();
    for (_, node) in path.into_iter().rev() {
        if scope_node(node.name()) {
            if let Some((_, Some(scopes))) = tree {
                scopes.extend(&key, state.text(), node, &mut options);
            } else {
                options.extend(scope_options(state.text(), node));
            }
        }
        key.pop();
    }
    static VALID: LazyLock<CompletionValidity> =
        LazyLock::new(|| Arc::new(|units, _, _| identifier(units)));
    Ok(Some(CompletionSourceResult {
        from,
        to: None,
        options: options.into(),
        filter: true,
        commit_characters: Vec::new(),
        valid_for: Some(VALID.clone()),
    }))
}

fn identifier(units: &[u16]) -> bool {
    // The pinned non-Unicode character class includes each surrogate unit.
    !units.is_empty()
        && units.iter().all(
            |unit| matches!(unit, 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a | 0xa1..=0xffff),
        )
}

fn scope_options(text: &Text, root: SyntaxNode<'_>) -> Vec<Arc<PickedCompletion>> {
    let mut options = Vec::new();
    collect_scope(root, |node, kind| {
        // The pin uses doc.sliceString here, with LF rather than lineSeparator.
        if let Ok(label) = text.iter_units(node.range()) {
            options.push(Arc::new(option(label.collect(), kind, None)));
        }
    });
    options
}

fn option(label: Vec<u16>, kind: &str, detail: Option<&str>) -> PickedCompletion {
    let kind: Vec<_> = kind.encode_utf16().collect();
    let detail: Option<Vec<_>> = detail.map(|text| text.encode_utf16().collect());
    PickedCompletion::from(&Completion {
        label: &label,
        kind: Some(&kind),
        detail: detail.as_deref(),
        ..Completion::new(&label)
    })
}

// The path of child indices identifies a scope within its immutable syntax
// snapshot, even if recovered nodes share a range. Keep items stable on that
// snapshot without sharing entries with a different parse.
#[derive(Debug, Default)]
pub(in crate::language) struct LocalScopes(Mutex<HashMap<Vec<usize>, Vec<Arc<PickedCompletion>>>>);

impl LocalScopes {
    fn extend(
        &self,
        key: &[usize],
        text: &Text,
        node: SyntaxNode<'_>,
        out: &mut Vec<Arc<PickedCompletion>>,
    ) {
        let mut scopes = self.0.lock().expect("Python completion scope cache");
        let options = match scopes.get(key) {
            Some(options) => options,
            None => scopes
                .entry(key.to_vec())
                .or_insert_with(|| scope_options(text, node)),
        };
        out.extend(options.iter().cloned());
    }
}
