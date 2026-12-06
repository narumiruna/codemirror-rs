use std::{
    collections::{HashMap, HashSet},
    ptr,
    sync::Arc,
};

use crate::{
    Assoc, EditError,
    autocomplete::utf16::{Completion, CompletionSource, PickedCompletion},
    language::{
        html::html_syntax_utf16, javascript::javascript_syntax_utf16, lezer::SyntaxNode,
        markdown::markdown_syntax_utf16,
    },
    utf16::{EditorState, Text},
};

use super::{
    super::{JavascriptScope, JavascriptScopeValue, scope::property_name, suppresses_completion},
    identifier, identifier_result,
};

/// A directly named object path and the full syntax name, as exact UTF-16 units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletionPath {
    pub path: Vec<Vec<u16>>,
    pub name: Vec<u16>,
}

/// Read a completion path from the active JavaScript-family tree, a stock HTML
/// JavaScript mount, or a configured Markdown code overlay that uses a
/// JavaScript-family parser. The caret is left-biased and counts UTF-16 units
/// in the original document. This reads published syntax without parsing or
/// evaluating source text.
///
/// Read full tokens, even when the caret is inside one. Stored breaks read as
/// LF regardless of the state's output separator. Computed receivers, calls,
/// and parenthesized receivers are not followed. Without a name, an explicit
/// query in an eligible context can return an empty path and name. This
/// includes a code segment start that exposes JavaScript language data even
/// when the left-biased query still sees host syntax. Otherwise return `None`
/// outside JavaScript syntax or for an out-of-bounds caret.
pub fn completion_path(
    state: &EditorState,
    position: usize,
    explicit: bool,
) -> Result<Option<CompletionPath>, EditError> {
    let text = state.text();
    if position > text.len() {
        return Ok(None);
    }
    if let Some(syntax) = javascript_syntax_utf16(state)? {
        return path_in_tree(text, syntax.tree().root(), position, explicit);
    }
    if let Some(html) = html_syntax_utf16(state)? {
        if let Some(mount) = html.completion_mount_at(position)
            && mount.local_scopes().is_some()
        {
            let root = mount
                .tree()
                .root_at(mount.range().start)
                .ok_or(EditError::InvalidRange)?;
            return path_in_tree(text, root, position, explicit);
        }
        // A left-biased syntax query can stop at the host token even when
        // JavaScript language data is visible, for example at a script start.
        if explicit
            && html
                .mount_at(position, Assoc::Before)
                .is_some_and(|mount| mount.local_scopes().is_some())
        {
            return Ok(Some(empty_path()));
        }
    }
    if let Some(markdown) = markdown_syntax_utf16(state)? {
        let side = Assoc::Before;
        if let Some(code) = markdown.code_content_at(position, Some(side))
            && code.local_scopes().is_some()
        {
            return path_in_tree(text, code.root_in_source(), position, explicit);
        }
        // Fences expose language data at the start of each code segment,
        // where the left-biased syntax query still resolves to Markdown.
        if explicit
            && markdown
                .code_overlay_at(position, side)
                .is_some_and(|code| code.local_scopes().is_some())
        {
            return Ok(Some(empty_path()));
        }
    }
    Ok(None)
}

fn path_in_tree(
    text: &Text,
    mut node: SyntaxNode<'_>,
    position: usize,
    explicit: bool,
) -> Result<Option<CompletionPath>, EditError> {
    let mut parent = None;
    while let Some(child) = node.children().find(|child| {
        let range = child.range();
        range.start < position && position <= range.end
    }) {
        parent = Some(node);
        node = child;
    }
    let read = |node: SyntaxNode<'_>| Ok(text.iter_units(node.range())?.collect::<Vec<_>>());
    let kind = node.name();
    if let Some(parent) = parent {
        if kind == "PropertyName" {
            return member_path(read, parent, read(node)?);
        }
        if matches!(kind, "." | "?.") && parent.name() == "MemberExpression" {
            return member_path(read, parent, Vec::new());
        }
    }
    if suppresses_completion(kind) {
        return Ok(None);
    }
    if kind == "VariableName" || node.range().len() < 20 {
        let name = read(node)?;
        if kind == "VariableName" || identifier(&name) {
            return Ok(Some(CompletionPath {
                path: Vec::new(),
                name,
            }));
        }
    }
    if kind == "MemberExpression" {
        return member_path(read, node, Vec::new());
    }
    Ok(explicit.then(empty_path))
}

fn empty_path() -> CompletionPath {
    CompletionPath {
        path: Vec::new(),
        name: Vec::new(),
    }
}

fn member_path<'a>(
    read: impl Fn(SyntaxNode<'a>) -> Result<Vec<u16>, EditError>,
    mut member: SyntaxNode<'a>,
    name: Vec<u16>,
) -> Result<Option<CompletionPath>, EditError> {
    let mut path = Vec::new();
    while let Some(object) = member.children().next() {
        match object.name() {
            "VariableName" => {
                path.push(read(object)?);
                path.reverse();
                return Ok(Some(CompletionPath { path, name }));
            }
            "MemberExpression" => {
                let Some(property) = object
                    .children()
                    .next_back()
                    .filter(|p| p.name() == "PropertyName")
                else {
                    return Ok(None);
                };
                path.push(read(property)?);
                member = object;
            }
            _ => break,
        }
    }
    Ok(None)
}

/// Snapshot caller-supplied scope data into an owned, shared completion source.
/// This does not install the source or run any code or getters. A caller can
/// register it as `autocomplete` on the JavaScript-family language data facet.
///
/// The replacement start is the caret minus the full name's unit length, not
/// the token start. Return `None` if this subtraction underflows. In a mount,
/// the result can start before the code segment. The host must check the edit
/// range before applying a pick. A missing or unavailable path segment also
/// returns `None`.
pub fn scope_completion_source(scope: &JavascriptScope<'_>) -> CompletionSource {
    let (targets, top) = snapshot(scope);
    Arc::new(move |state, position, explicit| {
        let Some(query) = completion_path(state, position, explicit)? else {
            return Ok(None);
        };
        let Some(from) = position.checked_sub(query.name.len()) else {
            return Ok(None);
        };
        let options = if query.path.is_empty() {
            &top
        } else {
            let mut target = &targets[0];
            for name in query.path {
                let Some(&next) = target.children.get(&name) else {
                    return Ok(None);
                };
                target = &targets[next];
            }
            &target.options
        };
        Ok(Some(identifier_result(from, options.clone())))
    })
}

type Items = Arc<[Arc<PickedCompletion>]>;

struct Target {
    children: HashMap<Vec<u16>, usize>,
    options: Items,
}

fn snapshot(scope: &JavascriptScope<'_>) -> (Vec<Target>, Items) {
    // Use indices for shared or cyclic caller data. References are used only
    // while building the snapshot and do not escape into the source.
    let mut indices = HashMap::from([(ptr::from_ref(scope), 0)]);
    let mut pending = vec![scope];
    let mut targets = Vec::new();
    let mut top = Vec::new();
    while let Some(scope) = pending.get(targets.len()).copied() {
        let root = targets.is_empty();
        let mut seen = HashSet::new();
        let mut children = HashMap::new();
        let mut options = Vec::new();
        for (depth, level) in (0..).zip(scope.levels()) {
            for entry in level {
                if !seen.insert(entry.name) {
                    continue;
                }
                let (callable, child) = match entry.value {
                    JavascriptScopeValue::Unavailable => continue,
                    JavascriptScopeValue::Value => (false, None),
                    JavascriptScopeValue::Object(child) => (false, Some(child)),
                    JavascriptScopeValue::Function(child) => (true, child),
                };
                let label: Vec<_> = entry.name.encode_utf16().collect();
                if let Some(child) = child {
                    let next = *indices.entry(ptr::from_ref(child)).or_insert_with(|| {
                        pending.push(child);
                        pending.len() - 1
                    });
                    children.insert(label.clone(), next);
                }
                if property_name(entry.name) {
                    options.push(option(&label, callable, false, -depth));
                    if root {
                        top.push(option(&label, callable, true, -depth));
                    }
                }
            }
        }
        targets.push(Target {
            children,
            options: options.into(),
        });
    }
    (targets, top.into())
}

fn option(label: &[u16], callable: bool, top: bool, boost: i32) -> Arc<PickedCompletion> {
    let kind = match (callable, top) {
        (true, _) if matches!(label.first(), Some(0x41..=0x5a)) => "class",
        (true, true) => "function",
        (true, false) => "method",
        (false, true) => "variable",
        (false, false) => "property",
    };
    let kind: Vec<_> = kind.encode_utf16().collect();
    Arc::new(PickedCompletion::from(&Completion {
        kind: Some(&kind),
        boost: Some(boost),
        ..Completion::new(label)
    }))
}
