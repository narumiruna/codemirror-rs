//! Lossless completion from `@codemirror/lang-javascript` 6.2.5.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};

use crate::{
    Assoc, EditError, LanguageData,
    autocomplete::{
        snippet::utf16::apply_snippet_completion,
        utf16::{
            Completion, CompletionSource, CompletionSourceResult, CompletionValidity, ListSource,
            PickedCompletion, apply_completion,
        },
    },
    language::{
        angular::angular_syntax_utf16,
        html::completion_context::{
            HtmlCompletionContext, SparseCompletionContext, markdown_mount_before,
        },
        javascript::{
            JavascriptOptions, auto_close_tag_input_utf16, javascript_language,
            javascript_syntax_utf16,
        },
        lezer::{SyntaxNode, UnitNode},
        markdown::markdown_syntax_utf16,
        unit_language,
        utf16::IndentContext,
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    },
    utf16::{EditorState, Extension, PreparedTransaction, Text},
};

use super::{collect_scope, identifier_unit, is_scope, snippets, suppresses_completion};

mod scope;

pub use scope::{CompletionPath, completion_path, scope_completion_source};

/// Attach stock JavaScript-family syntax and both stock completion sources.
/// JSX and TSX also install tag closing. The host owns the completion session.
pub fn javascript_extension(options: JavascriptOptions) -> Extension {
    Extension::group([
        javascript_language(options).utf16_extension(),
        completion_support(options.typescript),
        if options.jsx {
            auto_close_tag_input_utf16()
        } else {
            Extension::default()
        },
    ])
}

/// Register the stock fixed and local sources, in source order, on the
/// JavaScript-family data facet. `typescript` selects the fixed catalog. Use
/// `false` for HTML stock mounts, including HTML's TypeScript scripts. This
/// does not install syntax, tag closing, or a completion session.
pub fn completion_support(typescript: bool) -> Extension {
    Extension::group([
        javascript_language(JavascriptOptions::default()).utf16_data(LanguageData::default().with(
            "autocomplete",
            keyword_completion_source(typescript).clone(),
        )),
        local_completion_support(),
    ])
}

/// Return a fixed catalog of keywords and snippets. The current syntax can
/// suppress a result even if the query is explicit. The source does not
/// modify the document; use [`apply_javascript_completion`] for a pick.
pub fn keyword_completion_source(typescript: bool) -> &'static CompletionSource {
    static JS: LazyLock<CompletionSource> = LazyLock::new(|| fixed_source(false));
    static TS: LazyLock<CompletionSource> = LazyLock::new(|| fixed_source(true));
    if typescript { &TS } else { &JS }
}

fn fixed_source(typescript: bool) -> CompletionSource {
    let options = snippets::options(typescript)
        .iter()
        .map(|item| {
            let label: Vec<_> = item.label.encode_utf16().collect();
            let detail: Option<Vec<_>> = item
                .detail
                .as_ref()
                .map(|detail| detail.encode_utf16().collect());
            let kind: Vec<_> = "keyword".encode_utf16().collect();
            let mut picked = PickedCompletion::from(&Completion {
                kind: Some(&kind),
                detail: detail.as_deref(),
                ..Completion::new(&label)
            });
            picked.snippet = snippets::javascript_completion_snippet(item)
                .map(|snippet| Arc::new(snippet.snippet()));
            Arc::new(picked)
        })
        .collect();
    let fixed = ListSource::new(options).into_source();
    Arc::new(move |state, pos, explicit| {
        let blocked = if let Some(angular) = angular_syntax_utf16(state)? {
            suppresses_fixed(UnitNode::angular(&angular), pos)
        } else if let Some(syntax) = unit_language::syntax(state)? {
            let root = match &syntax {
                unit_language::UnitSyntax::Template(template) => UnitNode::template(template),
                _ => syntax.unit_root(),
            };
            suppresses_fixed(root, pos)
        } else if let Some(wrapper) = yaml_frontmatter_syntax_utf16(state)? {
            suppresses_fixed(UnitNode::frontmatter(&wrapper), pos)
        } else if let Some(markdown) = markdown_syntax_utf16(state)? {
            markdown
                .mounted_root_at(pos, Some(Assoc::Before))
                .is_some_and(|root| suppresses_fixed(root, pos))
        } else {
            false
        };
        if blocked {
            Ok(None)
        } else {
            fixed(state, pos, explicit)
        }
    })
}

fn suppresses_fixed(mut node: UnitNode<'_>, pos: usize) -> bool {
    let mut blocked = false;
    loop {
        if node.syntax().node_type().is_some_and(|kind| kind.is_top()) {
            blocked = false;
        }
        blocked |= suppresses_completion(node.syntax().name());
        let Some(child) = node.enter(pos, Some(Assoc::Before)) else {
            return blocked;
        };
        node = child;
    }
}

/// Prepare the stock action for a pick from the fixed catalog. Keyword and
/// local-name items use string insertion. The caller checks eligibility and
/// supplies the current replacement range. Read-only states decline the pick.
pub fn apply_javascript_completion<'a>(
    state: &'a EditorState,
    range: Range<usize>,
    item: &PickedCompletion,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    let Some(snippet) = &item.snippet else {
        return apply_completion(state, range, &item.as_completion());
    };
    let indent = IndentContext::new(state, Default::default())?;
    apply_snippet_completion(
        state,
        snippet,
        range,
        &indent.indent_string(indent.unit()),
        item,
    )
}

/// Register the shared local source on the stock JavaScript-family data facet.
/// Use it with a synchronous JavaScript-family attachment, stock HTML mounts,
/// or embedded JavaScript in Angular or Vue. It does not install syntax or start
/// a completion session.
pub fn local_completion_support() -> Extension {
    javascript_language(JavascriptOptions::default())
        .utf16_data(LanguageData::default().with("autocomplete", local_completion_source().clone()))
}

/// Get the shared local completion source. It reads a current direct JavaScript
/// tree, a JavaScript-family HTML mount, or embedded JavaScript in Angular or Vue.
/// It does not parse or evaluate text. It returns definitions in inner-to-outer scope order,
/// including later and duplicate definitions. The completion session handles
/// ranking and deduplication. Without syntax, an explicit query gets an empty context.
/// Bounded parser recovery can differ from Lezer on incomplete input.
pub fn local_completion_source() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> = LazyLock::new(|| Arc::new(complete_local));
    &SOURCE
}

fn complete_local(
    state: &EditorState,
    position: usize,
    explicit: bool,
) -> Result<Option<CompletionSourceResult>, EditError> {
    if position > state.text().len() {
        return Ok(None);
    }
    if let Some(syntax) = javascript_syntax_utf16(state)? {
        return complete_tree(
            state,
            position,
            explicit,
            syntax.tree().root(),
            &syntax.local_scopes,
        );
    }
    if let Some(context) = HtmlCompletionContext::active(state)? {
        let embedded = match &context {
            HtmlCompletionContext::Angular(angular) => angular
                .region_at(position, Assoc::Before)
                .and_then(|region| region.script_before(position))
                .map(|script| (script.tree(), script.range().start, &script.local_scopes)),
            HtmlCompletionContext::Vue(vue) => vue
                .template_at(position, Assoc::Before)
                .and_then(|template| template.expression_before(position))
                .map(|expr| (expr.tree(), expr.range().start, &expr.local_scopes)),
            HtmlCompletionContext::Html(_) => None,
        };
        let mounted = embedded.or_else(|| {
            let mount = context.mount_before(position)?;
            Some((mount.tree(), mount.range().start, mount.local_scopes()?))
        });
        if let Some((tree, offset, scopes)) = mounted {
            let root = tree.root_at(offset).ok_or(EditError::InvalidRange)?;
            return complete_tree(state, position, explicit, root, scopes);
        }
    }
    if let Some(markdown) = markdown_syntax_utf16(state)? {
        if let Some(code) = markdown.code_content_at(position, Some(Assoc::Before))
            && let Some(scopes) = code.local_scopes()
        {
            return complete_tree(state, position, explicit, code.root_in_source(), scopes);
        }
        if let Some((_, mount)) = markdown_mount_before(&markdown, position)
            && let Some(scopes) = mount.local_scopes()
        {
            let root = mount
                .tree()
                .root_at(mount.range().start)
                .ok_or(EditError::InvalidRange)?;
            return complete_tree(state, position, explicit, root, scopes);
        }
    }
    if let Some(context) = SparseCompletionContext::active(state)? {
        if let Some(base) = context.base_before(position)
            && let Some(scopes) = base.services.local_scopes()
        {
            return complete_tree(state, position, explicit, base.root(), scopes);
        }
        if let Some((_, mount)) = context.mount_before(position)
            && let Some(scopes) = mount.local_scopes()
        {
            let root = mount
                .tree()
                .root_at(mount.range().start)
                .ok_or(EditError::InvalidRange)?;
            return complete_tree(state, position, explicit, root, scopes);
        }
    }
    Ok(explicit.then(|| identifier_result(position, Vec::new())))
}

fn complete_tree(
    state: &EditorState,
    position: usize,
    explicit: bool,
    mut node: SyntaxNode<'_>,
    scopes: &LocalScopes,
) -> Result<Option<CompletionSourceResult>, EditError> {
    let mut path = vec![node];
    let mut key = Vec::new();
    while let Some((index, child)) = node.children().enumerate().find(|(_, child)| {
        let range = child.range();
        range.start < position && position <= range.end
    }) {
        node = child;
        path.push(child);
        key.push(index);
    }
    if suppresses_completion(node.name()) {
        return Ok(None);
    }
    let range = node.range();
    let from = if node.name() == "VariableName"
        || (range.len() < 20 && identifier(&state.slice_doc(range.clone())?))
    {
        range.start
    } else if explicit {
        position
    } else {
        return Ok(None);
    };
    let mut options = Vec::new();
    for scope in path.into_iter().rev() {
        if is_scope(scope.name()) {
            scopes.extend(&key, state.text(), scope, &mut options);
        }
        key.pop();
    }
    Ok(Some(identifier_result(from, options)))
}

fn identifier_result(
    from: usize,
    options: impl Into<Arc<[Arc<PickedCompletion>]>>,
) -> CompletionSourceResult {
    static VALID: LazyLock<CompletionValidity> =
        LazyLock::new(|| Arc::new(|units, _, _| identifier(units)));
    CompletionSourceResult {
        from,
        to: None,
        options: options.into(),
        filter: true,
        commit_characters: Vec::new(),
        valid_for: Some(VALID.clone()),
    }
}

fn identifier(units: &[u16]) -> bool {
    !units.is_empty() && units.iter().copied().all(identifier_unit)
}

type Options = Vec<Arc<PickedCompletion>>;

// Child indices identify even recovered scopes that share a range. Keep each
// scope's items stable on this snapshot, not across a different parse.
#[derive(Debug, Default)]
pub(in crate::language) struct LocalScopes(Mutex<HashMap<Vec<usize>, Options>>);

impl LocalScopes {
    fn extend(&self, key: &[usize], text: &Text, scope: SyntaxNode<'_>, out: &mut Options) {
        let mut scopes = self.0.lock().expect("JavaScript completion scope cache");
        let options = match scopes.get(key) {
            Some(options) => options,
            None => scopes
                .entry(key.to_vec())
                .or_insert_with(|| scope_options(text, scope)),
        };
        out.extend(options.iter().cloned());
    }
}

fn scope_options(text: &Text, scope: SyntaxNode<'_>) -> Options {
    let mut options = Vec::new();
    collect_scope(
        scope,
        SyntaxNode::children,
        SyntaxNode::name,
        |node, kind| {
            // Labels use doc.sliceString (stored breaks as LF), unlike the word
            // and validity checks, which use state.sliceDoc.
            if let Ok(label) = text.iter_units(node.range()) {
                let label: Vec<_> = label.collect();
                let kind: Vec<_> = kind.encode_utf16().collect();
                options.push(Arc::new(PickedCompletion::from(&Completion {
                    kind: Some(&kind),
                    ..Completion::new(&label)
                })));
            }
        },
    );
    options
}
