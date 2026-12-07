//! Synchronous Go completion source queries from `@codemirror/lang-go` 6.0.1.
//! Positions and labels use exact UTF-16 units. These sources do not install
//! a completion session, ranking, input handlers, or a popup. They query the
//! published syntax tree, including a partial root or mounted Go code. Different
//! parser recovery can give different results on incomplete code.
//! See `docs/licenses/codemirror-lang-go.txt`.

use std::{
    iter,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditError, LanguageData,
    autocomplete::utf16::{
        Completion, CompletionSource as SharedSource, CompletionSourceResult, CompletionValidity,
        ListSource, PickedCompletion,
    },
    language::{
        angular::angular_syntax_utf16,
        lezer::{SyntaxNode, UnitNode},
        markdown::markdown_syntax_utf16,
        unit_language,
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    },
    language_data::go_language,
    utf16::{EditorState, Extension},
};

use super::{GoSnippet, KEYWORDS, SNIPPETS};
mod scope;
use scope::{LocalOption, get_scope, is_scope};

/// An `autocomplete` value. Query it on the state that supplied it, at a
/// UTF-16 offset. Clones retain source identity (`Arc::ptr_eq`).
pub type CompletionSource =
    Arc<dyn Fn(&EditorState, usize, bool) -> Option<CompletionResult> + Send + Sync>;

/// One option. A local name can include an unpaired surrogate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletionOption {
    pub label: Vec<u16>,
    pub detail: Option<&'static str>,
    pub kind: &'static str,
    /// For a snippet pick, pass the parsed template and replacement range to
    /// [`crate::autocomplete::snippet::utf16::insert_snippet`].
    pub snippet: Option<&'static GoSnippet>,
}

/// Unranked options in source order. The replacement ends at the query position.
#[derive(Clone, Debug)]
pub struct CompletionResult {
    pub from: usize,
    pub options: Arc<[CompletionOption]>,
    valid_for: fn(&[u16]) -> bool,
}

impl CompletionResult {
    /// Check the entire current replacement text for result reuse. Pass the
    /// units from `EditorState::slice_doc` for the current replacement range.
    pub fn valid_for(&self, text: &[u16]) -> bool {
        (self.valid_for)(text)
    }
}

/// Attach the stock lossless Go parser and its fixed and local sources, in
/// that order. Use `go_language().utf16_extension()` for the parser alone.
/// Read the sources with [`crate::autocomplete::utf16::completion_sources_at`]
/// or use `language_data_at::<CompletionSource>("autocomplete", pos, Assoc::Before)`
/// for the Go-specific API. Each call creates a new fixed source for each API
/// and shares the local sources and individual fixed items. To use them with
/// caller-driven parsing, give a Go viewport attachment higher precedence.
pub fn go_extension() -> Extension {
    Extension::group([
        go_language().viewport_with_budget(crate::language::lezer::timed::stock_budget()),
        completion_support(),
    ])
}

/// Register both completion sources without attaching a parser. Use this
/// with a Go parser mounted in Markdown or in a YAML front matter body.
pub fn completion_support() -> Extension {
    static LOCAL: LazyLock<CompletionSource> = LazyLock::new(|| {
        Arc::new(|state, pos, explicit| {
            let (from, options) = local_options(state, pos, explicit).ok()??;
            Some(CompletionResult {
                from,
                options: options
                    .into_iter()
                    .map(|o| CompletionOption {
                        label: o.item.label.clone(),
                        kind: o.kind,
                        detail: None,
                        snippet: None,
                    })
                    .collect(),
                valid_for: identifier,
            })
        })
    });
    let shared = fixed_source();
    let list = shared.clone();
    let fixed: CompletionSource = Arc::new(move |state, pos, explicit| {
        Some(CompletionResult {
            from: list(state, pos, explicit).ok()??.from,
            options: FIXED_OPTIONS.clone(),
            valid_for: |text| text.iter().copied().all(ascii_word),
        })
    });
    let language = go_language();
    let register = |data| language.utf16_data(data);
    Extension::group([
        register(LanguageData::default().with("autocomplete", fixed)),
        register(LanguageData::default().with("autocomplete", LOCAL.clone())),
        register(LanguageData::default().with("autocomplete", shared)),
        register(LanguageData::default().with("autocomplete", local_completion_source().clone())),
    ])
}

/// Get the same local-name source that [`go_extension`] registers. It can
/// also query a bare Go parser. When called directly in another language,
/// supported syntax trees can still determine the prefix and suppress results.
/// The source does not parse unpublished Go viewport positions.
pub fn local_completion_source() -> &'static SharedSource {
    static SOURCE: LazyLock<SharedSource> = LazyLock::new(|| Arc::new(shared_local));
    &SOURCE
}

static FIXED_OPTIONS: LazyLock<Arc<[CompletionOption]>> = LazyLock::new(|| {
    SNIPPETS
        .iter()
        .map(|snippet| CompletionOption {
            label: snippet.label.encode_utf16().collect(),
            detail: snippet.detail,
            kind: "keyword",
            snippet: Some(snippet),
        })
        .chain(
            KEYWORDS
                .split_ascii_whitespace()
                .map(|label| CompletionOption {
                    label: label.encode_utf16().collect(),
                    detail: None,
                    kind: "keyword",
                    snippet: None,
                }),
        )
        .collect()
});

fn picked(option: &CompletionOption) -> Arc<PickedCompletion> {
    let detail: Option<Vec<_>> = option.detail.map(|text| text.encode_utf16().collect());
    let kind: Vec<_> = option.kind.encode_utf16().collect();
    let mut item = PickedCompletion::from(&Completion {
        detail: detail.as_deref(),
        kind: Some(&kind),
        ..Completion::new(&option.label)
    });
    item.snippet = option.snippet.map(|snippet| Arc::new(snippet.snippet()));
    Arc::new(item)
}

static ITEMS: LazyLock<Vec<Arc<PickedCompletion>>> =
    LazyLock::new(|| FIXED_OPTIONS.iter().map(picked).collect());

/// The stock snippet options, in export order. A Go picker returns these same objects.
pub fn snippets() -> &'static [Arc<PickedCompletion>] {
    &ITEMS[..SNIPPETS.len()]
}

fn fixed_source() -> SharedSource {
    // Each go() has its own array, but shares every snippet and keyword.
    let list = ListSource::new(ITEMS.clone()).into_source();
    Arc::new(move |state, position, explicit| {
        with_path(state, position, |path, _, _| {
            for node in path.iter().rev() {
                if suppressed(node.name()) {
                    return Ok(None);
                }
                if node.node_type().is_some_and(|row| row.is_top()) {
                    break;
                }
            }
            list(state, position, explicit)
        })
    })
}

fn shared_local(
    state: &EditorState,
    position: usize,
    explicit: bool,
) -> Result<Option<CompletionSourceResult>, EditError> {
    static VALID: LazyLock<CompletionValidity> =
        LazyLock::new(|| Arc::new(|text, _, _| identifier(text)));
    Ok(
        local_options(state, position, explicit)?.map(|(from, options)| CompletionSourceResult {
            from,
            to: None,
            options: options.into_iter().map(|o| o.item).collect(),
            filter: true,
            commit_characters: Vec::new(),
            valid_for: Some(VALID.clone()),
        }),
    )
}

fn local_options(
    state: &EditorState,
    position: usize,
    explicit: bool,
) -> Result<Option<(usize, Vec<LocalOption>)>, EditError> {
    with_path(state, position, |path, name, range| {
        if suppressed(name) {
            return Ok(None);
        }
        let from = if name == "VariableName"
            || (range.len() < 20 && identifier(&state.slice_doc(range.clone())?))
        {
            range.start
        } else if explicit {
            position
        } else {
            return Ok(None);
        };
        let mut options = Vec::new();
        for node in path.iter().rev().filter(|node| is_scope(node.name())) {
            options.extend_from_slice(&get_scope(state.text(), *node).0);
        }
        Ok(Some((from, options)))
    })
}

// Resolve on the public snapshot only. A lookup past its last child stays on
// the root. Availability can include private work and is not a syntax lookup.
fn with_path<T>(
    state: &EditorState,
    position: usize,
    query: impl Fn(&[SyntaxNode<'_>], &str, Range<usize>) -> Result<Option<T>, EditError>,
) -> Result<Option<T>, EditError> {
    if position > state.text().len() {
        return Ok(None);
    }
    let resolve = |root: UnitNode<'_>| {
        let path: Vec<_> =
            iter::successors(Some(root), |node| node.enter(position, Some(Assoc::Before)))
                .map(UnitNode::absolute)
                .collect();
        let inner = *path.last().unwrap();
        query(&path, inner.name(), inner.range())
    };
    if let Some(syntax) = unit_language::syntax(state)? {
        return resolve(match &syntax {
            unit_language::UnitSyntax::Template(s) => UnitNode::template(s),
            unit_language::UnitSyntax::Php(s) => UnitNode::php(s),
            _ => syntax.unit_root(),
        });
    }
    if let Some(markdown) = markdown_syntax_utf16(state)? {
        if let Some(root) = markdown.mounted_root_at(position, Some(Assoc::Before)) {
            return resolve(root);
        }
        let inner = markdown
            .node_path(position, Assoc::Before)
            .last()
            .unwrap_or(markdown.root());
        return query(&[], inner.kind().name(), inner.range());
    }
    if let Some(wrapper) = yaml_frontmatter_syntax_utf16(state)? {
        return resolve(UnitNode::frontmatter(&wrapper));
    }
    if let Some(syntax) = angular_syntax_utf16(state)? {
        return resolve(UnitNode::angular(&syntax));
    }
    if let Some(tree) = unit_language::foreign_tree(state)? {
        return resolve(UnitNode::unmounted(tree.root()));
    }
    query(&[], "", 0..0)
}

fn suppressed(name: &str) -> bool {
    matches!(
        name,
        "String"
            | "LineComment"
            | "BlockComment"
            | "DefName"
            | "LabelName"
            | "FieldName"
            | "."
            | "?."
    )
}

fn ascii_word(unit: u16) -> bool {
    matches!(unit, 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a)
}

fn identifier(text: &[u16]) -> bool {
    // The pin's non-Unicode regex accepts each unit in U+00A1..=U+FFFF.
    !text.is_empty()
        && text
            .iter()
            .copied()
            .all(|unit| ascii_word(unit) || unit == 0x24 || unit >= 0xa1)
}
