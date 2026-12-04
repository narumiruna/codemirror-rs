use crate::language::lezer::SyntaxNode;

use super::PythonNode;

pub(super) fn suppressed(name: &str) -> bool {
    matches!(name, "String" | "FormatString" | "Comment" | "PropertyName")
}

pub(super) fn scope_node(name: &str) -> bool {
    matches!(
        name,
        "Script"
            | "Body"
            | "FunctionDefinition"
            | "ClassDefinition"
            | "LambdaExpression"
            | "ForStatement"
            | "MatchClause"
    )
}

pub(super) trait ScopeNode: Copy {
    fn name(&self) -> &str;
    fn children(self) -> impl DoubleEndedIterator<Item = Self>;
}

impl ScopeNode for PythonNode<'_> {
    fn name(&self) -> &str {
        (*self).name()
    }

    fn children(self) -> impl DoubleEndedIterator<Item = Self> {
        self.children()
    }
}

impl ScopeNode for SyntaxNode<'_> {
    fn name(&self) -> &str {
        (*self).name()
    }

    fn children(self) -> impl DoubleEndedIterator<Item = Self> {
        self.children()
    }
}

pub(super) fn collect_scope<N: ScopeNode>(root: N, mut define: impl FnMut(N, &'static str)) {
    let mut pending = vec![(root, true)];
    while let Some((node, outer)) = pending.pop() {
        if !gather(node, outer, &mut define) && (outer || !scope_node(node.name())) {
            pending.extend(node.children().rev().map(|child| (child, false)));
        }
    }
}

// Return true to skip the node's descendants.
fn gather<N: ScopeNode>(node: N, outer: bool, define: &mut impl FnMut(N, &'static str)) -> bool {
    let definition = match node.name() {
        "FunctionDefinition" => Some("function"),
        "ClassDefinition" => Some("class"),
        "CapturePattern" | "AsPattern" => Some("variable"),
        _ => None,
    };
    if let Some(kind) = definition {
        if !outer && let Some(id) = node.children().find(|child| child.name() == "VariableName") {
            define(id, kind);
        }
        return !outer;
    }
    match node.name() {
        "ForStatement" if outer => {
            for child in node.children().take_while(|child| child.name() != "in") {
                if child.name() == "VariableName" {
                    define(child, "variable");
                }
            }
        }
        "ImportStatement" => {
            let mut children = node.children().peekable();
            let kind = if children.peek().is_some_and(|child| child.name() == "from") {
                "variable"
            } else {
                "namespace"
            };
            children.find(|child| child.name() == "import");
            while let Some(child) = children.next() {
                if child.name() == "VariableName"
                    && children.peek().is_none_or(|next| next.name() != "as")
                {
                    define(child, kind);
                }
            }
        }
        "AssignStatement" => {
            for child in node.children() {
                match child.name() {
                    "VariableName" => define(child, "variable"),
                    ":" | "AssignOp" => break,
                    _ => {}
                }
            }
        }
        "ParamList" => {
            let mut previous: Option<N> = None;
            for child in node.children() {
                if child.name() == "VariableName"
                    && previous.is_none_or(|prev| {
                        !prev.name().contains('*') && !prev.name().contains("AssignOp")
                    })
                {
                    define(child, "variable");
                }
                previous = Some(child);
            }
        }
        _ => {}
    }
    false
}
