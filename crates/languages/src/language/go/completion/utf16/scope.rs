//! The pin asks for an IncludeAnonymous cursor, but @lezer/common 1.5.7
//! does not call iterate's enter callback on anonymous Trees. Even a reused
//! repeat over 8192 units does not own options from an enclosing scope.
use std::sync::Arc;

use crate::{
    autocomplete::utf16::{Completion, PickedCompletion},
    language::lezer::SyntaxNode,
    utf16::Text,
};

#[derive(Clone)]
pub(super) struct LocalOption {
    pub item: Arc<PickedCompletion>,
    pub kind: &'static str,
}

pub(super) struct GoScope(pub Vec<LocalOption>);

pub(super) fn is_scope(name: &str) -> bool {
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

pub(super) fn get_scope(text: &Text, root: SyntaxNode<'_>) -> Arc<GoScope> {
    root.cached(|| {
        let mut options = Vec::new();
        let mut pending: Vec<_> = root.children().rev().collect();
        while let Some(named) = pending.pop() {
            let gather = match named.name() {
                "FunctionDecl" => Some(("function", None)),
                "VarDecl" => Some(("var", Some("VarSpec"))),
                "ConstDecl" => Some(("constant", Some("ConstSpec"))),
                "TypeDecl" => Some(("type", Some("TypeSpec"))),
                "ImportDecl" => Some(("constant", Some("ImportSpec"))),
                "Parameter" => Some(("var", None)),
                _ => None,
            };
            if let Some((kind, spec)) = gather {
                collect_defs(text, named, kind, spec, &mut options);
                continue;
            }
            if is_scope(named.name()) {
                continue;
            }
            pending.extend(named.children().rev());
        }
        GoScope(options)
    })
}

fn collect_defs(
    text: &Text,
    node: SyntaxNode<'_>,
    kind: &'static str,
    spec: Option<&str>,
    options: &mut Vec<LocalOption>,
) {
    for child in node.children() {
        if child.name() == "DefName" {
            if let Ok(label) = text.iter_units(child.range()) {
                let label: Vec<_> = label.collect();
                let item = PickedCompletion::from(&Completion {
                    kind: Some(&kind.encode_utf16().collect::<Vec<_>>()),
                    ..Completion::new(&label)
                });
                options.push(LocalOption {
                    item: Arc::new(item),
                    kind,
                });
            }
        } else if child.name() == "SpecList" || spec == Some(child.name()) {
            collect_defs(text, child, kind, spec, options);
        }
    }
}
