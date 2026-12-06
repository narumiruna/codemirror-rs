//! Synchronous Go completion source queries from `@codemirror/lang-go` 6.0.1.
//! Positions and labels use exact UTF-16 units. These sources do not install
//! a completion session, ranking, input handlers, or a popup. They query the
//! active Go tree at covered positions, including mounted Go code. Different
//! parser recovery can give different results on incomplete code.
//! See `docs/licenses/codemirror-lang-go.txt`.

use std::{
    iter,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditError, LanguageData,
    autocomplete::utf16::{
        Completion, CompletionSource as SharedSource, CompletionSourceResult, CompletionValidity,
        ListSource, PickedCompletion,
    },
    language::{
        go::go_syntax_utf16,
        lezer::{SyntaxNode, UnitNode},
        markdown::markdown_syntax_utf16,
        unit_language,
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    },
    language_data::{NativeLanguage, go_language},
    utf16::{EditorState, Extension, Text},
};

use super::{GoSnippet, KEYWORDS, SNIPPETS};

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
/// and reuses the local sources and fixed catalogs. To use these sources with
/// caller-driven parsing, give a Go viewport attachment higher precedence.
pub fn go_extension() -> Extension {
    Extension::group([go_language().utf16_extension(), completion_support()])
}

/// Register both completion sources without attaching a parser. Use this
/// with a Go parser mounted in Markdown or in a YAML front matter body.
pub fn completion_support() -> Extension {
    static LOCAL: LazyLock<CompletionSource> = LazyLock::new(|| {
        Arc::new(|state, pos, explicit| {
            let (from, options) = local_options(state, pos, explicit).ok()??;
            Some(CompletionResult {
                from,
                options: options.into(),
                valid_for: identifier,
            })
        })
    });
    let fixed: CompletionSource = Arc::new(|state, pos, explicit| {
        Some(CompletionResult {
            from: shared_fixed(state, pos, explicit).ok()??.from,
            options: FIXED_OPTIONS.clone(),
            valid_for: |text| text.iter().copied().all(ascii_word),
        })
    });
    let shared: SharedSource = Arc::new(shared_fixed);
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

fn shared_fixed(
    state: &EditorState,
    position: usize,
    explicit: bool,
) -> Result<Option<CompletionSourceResult>, EditError> {
    static LIST: LazyLock<SharedSource> =
        LazyLock::new(|| ListSource::new(FIXED_OPTIONS.iter().map(picked).collect()).into_source());
    with_go_root(state, position, |root| {
        if let Some(root) = root {
            if resolve_path(root, position)
                .iter()
                .any(|node| suppressed(node.name()))
            {
                return Ok(None);
            }
        } else if !go_language().is_active_at_utf16(state, position, Assoc::Before)? {
            return Ok(None);
        }
        LIST(state, position, explicit)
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
            options: options.iter().map(picked).collect(),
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
) -> Result<Option<(usize, Vec<CompletionOption>)>, EditError> {
    with_go_root(state, position, |root| {
        if let Some(root) = root {
            return local_options_in_path(state, position, explicit, &resolve_path(root, position));
        }
        if let Some(syntax) = unit_language::syntax(state)? {
            // Go's exported source tests the current syntax by name, even
            // when called directly in a state that has a different parser.
            let path: Vec<_> = iter::successors(Some(syntax.unit_root()), |node| {
                node.enter(position, Some(Assoc::Before))
            })
            .map(UnitNode::absolute)
            .collect();
            return local_options_in_path(state, position, explicit, &path);
        }
        Ok(explicit.then(|| (position, Vec::new())))
    })
}

fn local_options_in_path(
    state: &EditorState,
    position: usize,
    explicit: bool,
    path: &[SyntaxNode<'_>],
) -> Result<Option<(usize, Vec<CompletionOption>)>, EditError> {
    let inner = *path.last().expect("path includes root");
    if suppressed(inner.name()) {
        return Ok(None);
    }
    let range = inner.range();
    let from = if inner.name() == "VariableName"
        || (range.len() < 20 && identifier(&state.slice_doc(range.clone())?))
    {
        range.start
    } else if explicit {
        position
    } else {
        return Ok(None);
    };
    let mut options = Vec::new();
    for scope in path
        .iter()
        .copied()
        .rev()
        .filter(|node| is_scope(node.name()))
    {
        collect_scope(state.text(), scope, &mut options);
    }
    Ok(Some((from, options)))
}

fn with_go_root<T>(
    state: &EditorState,
    position: usize,
    query: impl FnOnce(Option<SyntaxNode<'_>>) -> Result<Option<T>, EditError>,
) -> Result<Option<T>, EditError> {
    if position > state.text().len() {
        return Ok(None);
    }
    if let Some(syntax) = go_syntax_utf16(state)? {
        if syntax.covers(position) {
            return query(Some(syntax.tree().root()));
        }
        return Ok(None);
    }
    if unit_language::is_active(&state.context(), NativeLanguage::Go)? {
        // The active viewport has not published a tree yet.
        return Ok(None);
    }
    if let Some(markdown) = markdown_syntax_utf16(state)? {
        // Language data enters both sides of a fenced segment's start, but
        // completion syntax resolves only from the left.
        let root = markdown
            .code_content_at(position, Some(Assoc::Before))
            .map(|code| code.root_in_source())
            .filter(|root| root.language_id() == Some(NativeLanguage::Go.into()));
        return query(root);
    }
    if let Some(wrapper) = yaml_frontmatter_syntax_utf16(state)? {
        let root = wrapper.body_root_before(position, |mount| {
            mount.tree.root().language_id() == Some(NativeLanguage::Go.into())
        });
        return query(root);
    }
    query(None)
}

fn resolve_path(mut node: SyntaxNode<'_>, position: usize) -> Vec<SyntaxNode<'_>> {
    let mut path = vec![node];
    while let Some(child) = node.children().find(|child| {
        let range = child.range();
        range.start < position && position <= range.end
    }) {
        path.push(child);
        node = child;
    }
    path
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

fn is_scope(name: &str) -> bool {
    matches!(
        name,
        "SourceFile"
            | "Block"
            | "FunctionDecl"
            | "MethodDecl"
            | "FunctionLiteral"
            | "ForStatement"
            | "SwitchStatement"
            | "TypeSwitchStatement"
            | "IfStatement"
    )
}

fn collect_scope(text: &Text, scope: SyntaxNode<'_>, options: &mut Vec<CompletionOption>) {
    let mut pending: Vec<_> = scope.children().rev().collect();
    while let Some(node) = pending.pop() {
        let (kind, spec) = match node.name() {
            "FunctionDecl" => ("function", None),
            "VarDecl" => ("var", Some("VarSpec")),
            "ConstDecl" => ("constant", Some("ConstSpec")),
            "TypeDecl" => ("type", Some("TypeSpec")),
            "ImportDecl" => ("constant", Some("ImportSpec")),
            "Parameter" => ("var", None),
            name => {
                if !is_scope(name) {
                    pending.extend(node.children().rev());
                }
                continue;
            }
        };
        collect_defs(text, node, kind, spec, options);
    }
}

fn collect_defs(
    text: &Text,
    node: SyntaxNode<'_>,
    kind: &'static str,
    spec: Option<&str>,
    options: &mut Vec<CompletionOption>,
) {
    for child in node.children() {
        if child.name() == "DefName" {
            if let Ok(label) = text.iter_units(child.range()) {
                options.push(CompletionOption {
                    label: label.collect(),
                    detail: None,
                    kind,
                    snippet: None,
                });
            }
        } else if child.name() == "SpecList" || spec == Some(child.name()) {
            collect_defs(text, child, kind, spec, options);
        }
    }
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
