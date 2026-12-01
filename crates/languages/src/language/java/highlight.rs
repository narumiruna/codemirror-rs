// Style rules from @lezer/java 1.2.1 src/highlight.js.
use std::ops::Range;

use super::{
    super::{
        HighlightSpan, HighlightTag, TagModifier,
        lezer::{
            ConfiguredHighlights, NodePropSource, NodeType, NodeTypes, StyledNode, select_tags,
            style_tags,
        },
    },
    JavaDocument, JavaNode, Node, stock_node_types,
};

pub(super) fn stock_style_tags() -> NodePropSource {
    use TagModifier::{Definition, Function, Standard};
    style_tags(
        [
            ("null", "null", None),
            ("instanceof", "operatorKeyword", None),
            ("this", "self", None),
            ("new super assert open to with void", "keyword", None),
            ("class interface extends implements enum var", "definitionKeyword", None),
            ("module package import", "moduleKeyword", None),
            (
                "switch while for if else case default do break continue return try catch finally throw yield",
                "controlKeyword",
                None,
            ),
            (
                "requires exports opens uses provides public private protected static transitive abstract final strictfp synchronized native transient volatile throws",
                "modifier",
                None,
            ),
            ("IntegerLiteral", "integer", None),
            ("FloatingPointLiteral", "float", None),
            ("StringLiteral TextBlock", "string", None),
            ("CharacterLiteral", "character", None),
            ("LineComment", "lineComment", None),
            ("BlockComment", "blockComment", None),
            ("BooleanLiteral", "bool", None),
            ("PrimitiveType", "typeName", Some(Standard)),
            ("TypeName", "typeName", None),
            ("Identifier", "variableName", None),
            ("MethodName/Identifier", "variableName", Some(Function)),
            ("Definition", "variableName", Some(Definition)),
            ("ArithOp", "arithmeticOperator", None),
            ("LogicOp", "logicOperator", None),
            ("BitOp", "bitwiseOperator", None),
            ("CompareOp", "compareOperator", None),
            ("AssignOp", "definitionOperator", None),
            ("UpdateOp", "updateOperator", None),
            ("Asterisk", "punctuation", None),
            ("Label", "labelName", None),
            ("( )", "paren", None),
            ("[ ]", "squareBracket", None),
            ("{ }", "brace", None),
            (".", "derefOperator", None),
            (", ;", "separator", None),
        ]
        .map(|(selector, name, modifier)| {
            let tag = HighlightTag::new(name);
            let tag = match modifier {
                Some(modifier) => tag.with_modifier(modifier),
                None => tag,
            };
            (selector, vec![tag])
        }),
    )
    .expect("valid pinned Java style selectors")
}

#[derive(Clone, Copy)]
struct GrammarNode<'a> {
    node: JavaNode<'a>,
    rows: &'a NodeTypes,
}

impl<'a> StyledNode<'a> for GrammarNode<'a> {
    fn child(self, index: usize) -> Option<Self> {
        Some(Self {
            node: self.node.children().nth(index)?,
            ..self
        })
    }

    fn range(self) -> Range<usize> {
        self.node.range()
    }

    fn name(self) -> &'a str {
        self.node.name()
    }

    fn node_type(self) -> Option<&'a NodeType> {
        self.rows.get(self.node.term())
    }
}

#[derive(Debug)]
pub(super) enum Highlights {
    Grammar(ConfiguredHighlights),
    Fallback(Vec<HighlightSpan<'static>>),
}

impl Highlights {
    pub(super) fn build(doc: &JavaDocument) -> Self {
        if doc.grammar_tree && doc.nodes.iter().all(|node| ordered(doc, node)) {
            Self::Grammar(ConfiguredHighlights::build(GrammarNode {
                node: doc.root(),
                rows: doc.node_types(),
            }))
        } else {
            Self::Fallback(collect_fallback(doc))
        }
    }

    pub(super) fn clipped(&self, range: Range<usize>) -> impl Iterator<Item = HighlightSpan<'_>> {
        let (grammar, fallback) = match self {
            Self::Grammar(spans) => (Some(spans.clipped(range.clone())), &[][..]),
            Self::Fallback(spans) => (None, spans.as_slice()),
        };
        let Range { start, end } = range;
        let first = fallback.partition_point(|span| span.range.end <= start);
        grammar.into_iter().flatten().chain(
            fallback[first..]
                .iter()
                .take_while(move |span| start < end && span.range.start < end)
                .map(move |span| HighlightSpan {
                    range: span.range.start.max(start)..span.range.end.min(end),
                    tags: span.tags,
                }),
        )
    }
}

fn ordered(doc: &JavaDocument, node: &Node) -> bool {
    if doc.node_type(node.term).is_none() || doc.text().slice(node.range.clone()).is_none() {
        return false;
    }
    let mut end = node.range.start;
    node.children.iter().all(|&id| {
        let range = &doc.nodes[id].range;
        if range.is_empty() {
            return true;
        }
        let ordered = end <= range.start && range.end <= node.range.end;
        end = range.end;
        ordered
    })
}

fn collect_fallback(doc: &JavaDocument) -> Vec<HighlightSpan<'static>> {
    // This walk also handles clipped recovery nodes. Use their names and
    // parents to select stock paint, but do not run configured rules on them.
    let rows = stock_node_types();
    let mut spans = Vec::new();
    let mut at = 0;
    let mut active: &[_] = &[];
    let mut pending = vec![(doc.root(), None)];
    while let Some((node, restore)) = pending.pop() {
        let (point, next) = if let Some(parent_tags) = restore {
            (node.data().range.end, parent_tags)
        } else {
            let parents = std::iter::successors(node.parent(), |parent| parent.parent());
            let next = rows
                .get(node.term())
                .and_then(|row| select_tags(row, parents.map(JavaNode::name)))
                .map_or(&[][..], |rule| rule.tags);
            pending.push((node, Some(active)));
            pending.extend(node.children().rev().map(|child| (child, None)));
            (node.data().range.start, next)
        };
        if active != next {
            if at < point && !active.is_empty() {
                spans.push(HighlightSpan {
                    range: at..point,
                    tags: active,
                });
            }
            at = at.max(point);
            active = next;
        }
    }
    spans
}
