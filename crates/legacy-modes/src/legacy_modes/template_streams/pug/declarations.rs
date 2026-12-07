//! Check declaration conflicts on the parsed function body. Keep each lexical
//! environment separate; a `var` crosses blocks but not a function boundary.

use std::collections::HashSet;

use super::{SyntaxNode, expression_children};

#[derive(Default)]
pub(super) struct Declarations<'a>(Vec<Scope<'a>>);

#[derive(Default)]
struct Scope<'a> {
    depth: usize,
    var_boundary: bool,
    lexical: HashSet<&'a str>,
    // In sloppy blocks two ordinary function declarations may share a name.
    block_functions: HashSet<&'a str>,
    vars: HashSet<&'a str>,
}

impl<'a> Declarations<'a> {
    pub(super) fn enter(
        &mut self,
        node: SyntaxNode<'_>,
        ancestors: &[SyntaxNode<'_>],
        source: &'a str,
        strict: bool,
    ) -> bool {
        let depth = ancestors.len();
        while self.0.last().is_some_and(|s| s.depth >= depth) {
            self.0.pop();
        }
        let parent = ancestors.last().map(|p| p.name());
        match node.name() {
            "Script" | "Block" | "ForStatement" | "SwitchBody" => {
                let var_boundary = node.name() == "Script"
                    || node.name() == "Block"
                        && matches!(
                            parent,
                            Some(
                                "ArrowFunction"
                                    | "FunctionExpression"
                                    | "FunctionDeclaration"
                                    | "MethodDeclaration"
                                    | "Property"
                                    | "StaticBlock"
                            )
                        );
                let mut scope = Scope {
                    depth,
                    var_boundary,
                    ..Default::default()
                };
                if node.name() == "Block"
                    && let Some(p) = ancestors.last()
                {
                    if var_boundary
                        && let Some(params) =
                            expression_children(*p).find(|n| n.name() == "ParamList")
                    {
                        scope.vars.extend(bindings(params, source));
                    } else if parent == Some("CatchClause") {
                        for child in expression_children(*p) {
                            if child.name() == "VariableDefinition" {
                                scope.vars.insert(&source[child.range()]);
                            } else if matches!(child.name(), "ObjectPattern" | "ArrayPattern")
                                && bindings(child, source)
                                    .into_iter()
                                    .any(|name| !scope.lexical.insert(name))
                            {
                                return false;
                            }
                        }
                    }
                }
                self.0.push(scope);
            }
            "VariableDeclaration" | "ForInSpec" | "ForOfSpec" => {
                let Some(kind) = expression_children(node)
                    .map(|c| c.name())
                    .find(|&n| matches!(n, "let" | "var" | "const"))
                else {
                    return true;
                };
                for child in expression_children(node) {
                    for name in bindings(child, source) {
                        if kind == "var" {
                            if !self.var(name) {
                                return false;
                            }
                        } else if name == "let" || !self.lexical(name, false) {
                            return false;
                        }
                    }
                }
            }
            "FunctionDeclaration" | "ClassDeclaration" => {
                let Some(binding) =
                    expression_children(node).find(|n| n.name() == "VariableDefinition")
                else {
                    return true;
                };
                let name = &source[binding.range()];
                let function = node.name() == "FunctionDeclaration";
                // A labelled or single-statement Annex B function is not a
                // direct lexical declaration of the enclosing statement list.
                if !matches!(parent, Some("Script" | "Block" | "SwitchBody")) {
                    return true;
                }
                return if function
                    && self.0.last().unwrap().var_boundary
                    && ancestors
                        .iter()
                        .rev()
                        .nth(1)
                        .is_none_or(|p| p.name() != "StaticBlock")
                {
                    self.var(name)
                } else {
                    let ordinary = function
                        && !strict
                        && !expression_children(node).any(|n| matches!(n.name(), "async" | "Star"));
                    self.lexical(name, ordinary)
                };
            }
            _ => {}
        }
        true
    }

    fn var(&mut self, name: &'a str) -> bool {
        for scope in self.0.iter_mut().rev() {
            if scope.lexical.contains(name) {
                return false;
            }
            scope.vars.insert(name);
            if scope.var_boundary {
                break;
            }
        }
        true
    }

    fn lexical(&mut self, name: &'a str, ordinary: bool) -> bool {
        let scope = self.0.last_mut().unwrap();
        if scope.vars.contains(name) {
            return false;
        }
        if !scope.lexical.insert(name) {
            return ordinary && scope.block_functions.contains(name);
        }
        if ordinary {
            scope.block_functions.insert(name);
        }
        true
    }
}

// Only binding patterns introduce names, not default expressions or computed keys.
pub(super) fn bindings<'a>(node: SyntaxNode<'_>, source: &'a str) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        match n.name() {
            "VariableDefinition" => names.push(&source[n.range()]),
            "ParamList" | "ArrayPattern" | "ObjectPattern" | "PatternProperty" => {
                stack.extend(expression_children(n))
            }
            _ => {}
        }
    }
    names
}
