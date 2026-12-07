use std::collections::HashSet;

use super::{SyntaxNode, expression_children};

// Only an ordinary function with a simple parameter list in non-strict code
// may repeat a bound name. A method or arrow always requires unique names.
// Return the strictness introduced by this body, or None for an early error.
pub(super) fn check(node: SyntaxNode<'_>, source: &str, strict: bool) -> Option<bool> {
    let ordinary = matches!(node.name(), "FunctionDeclaration" | "FunctionExpression");
    if !ordinary
        && !matches!(
            node.name(),
            "MethodDeclaration" | "Property" | "ArrowFunction"
        )
    {
        return Some(false);
    }
    let mut children = expression_children(node);
    let Some(params) = children.find(|child| child.name() == "ParamList") else {
        // A single unparenthesized arrow parameter is simple. Its body can
        // still introduce strict mode for nested functions.
        return Some(
            node.name() == "ArrowFunction" && node.children().any(|ch| directive(ch, source)),
        );
    };
    if matches!(node.name(), "MethodDeclaration" | "Property")
        && let Some(accessor) =
            expression_children(node).find(|ch| matches!(ch.name(), "get" | "set"))
    {
        let mut count = 0;
        for child in expression_children(params) {
            match child.name() {
                "Spread" => return None,
                "ArrayPattern" | "ObjectPattern" | "VariableDefinition" => count += 1,
                _ => {}
            }
        }
        if count != usize::from(accessor.name() == "set") {
            return None;
        }
    }
    let local_strict = children.any(|ch| directive(ch, source));
    let simple = expression_children(params)
        .all(|ch| matches!(ch.name(), "(" | ")" | "," | "VariableDefinition"));
    if local_strict && !simple {
        return None;
    }
    if !(simple && ordinary && !strict && !local_strict) {
        let mut names = HashSet::new();
        if super::declarations::bindings(params, source)
            .into_iter()
            .any(|name| !names.insert(name))
        {
            return None;
        }
    }
    Some(local_strict)
}

fn directive(block: SyntaxNode<'_>, source: &str) -> bool {
    if block.name() != "Block" {
        return false;
    }
    for stmt in expression_children(block).skip(1) {
        if stmt.name() != "ExpressionStatement" {
            break;
        }
        let Some(literal) = expression_children(stmt)
            .next()
            .filter(|ch| ch.name() == "String")
        else {
            break;
        };
        if matches!(&source[literal.range()], "\"use strict\"" | "'use strict'") {
            return true;
        }
    }
    false
}
