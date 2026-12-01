// Stock style selectors from @lezer/cpp 1.1.6 src/highlight.js.
// See docs/licenses/codemirror-lang-cpp.txt.
use codemirror_language::highlight::Style;
use std::sync::LazyLock;

use super::{
    super::{
        HighlightSpan, HighlightTag, TokenTable,
        lezer::{ConfiguredHighlights, NodePropSource, style_tags},
        line_projection::splits_crlf,
    },
    CppDocument, CppNode,
    CppNodeKind::*,
};

macro_rules! styles {
    ($($style:ident => $name:literal),* $(,)?) => {
        #[derive(Clone, Copy, Eq, PartialEq)]
        enum Tag { $($style,)* }

        impl Tag {
            fn tags(self) -> &'static [HighlightTag] {
                static TAGS: LazyLock<Vec<Vec<HighlightTag>>> = LazyLock::new(|| {
                    let custom = TokenTable::new();
                    [$($name,)*].into_iter().map(|name| {
                        Style::resolve(name, &custom).expect("valid upstream highlight tag").tags
                    }).collect()
                });
                &TAGS[self as usize]
            }
        }
    };
}

styles! {
    DefinitionKeyword => "definitionKeyword",
    Modifier => "modifier",
    ControlKeyword => "controlKeyword",
    OperatorKeyword => "operatorKeyword",
    Null => "null",
    SelfName => "self",
    Bool => "bool",
    StandardType => "typeName.standard",
    Type => "typeName",
    Property => "propertyName",
    FunctionProperty => "propertyName.function",
    Namespace => "namespace",
    Label => "labelName",
    Variable => "variableName",
    FunctionVariable => "variableName.function",
    FunctionDefinition => "variableName.definition.function",
    Operator => "operator",
    Arithmetic => "arithmeticOperator",
    Logic => "logicOperator",
    Bitwise => "bitwiseOperator",
    Compare => "compareOperator",
    Assign => "definitionOperator",
    Update => "updateOperator",
    LineComment => "lineComment",
    BlockComment => "blockComment",
    Number => "number",
    String => "string",
    SpecialString => "string.special",
    Character => "character",
    Escape => "escape",
    Literal => "literal",
    Meta => "meta",
    ProcessingInstruction => "processingInstruction",
    Macro => "name.special",
    Paren => "paren",
    SquareBracket => "squareBracket",
    Brace => "brace",
    AngleBracket => "angleBracket",
    Dereference => "derefOperator",
    Separator => "separator",
}

pub(super) fn stock_style_tags() -> NodePropSource {
    use Tag::*;
    // The pin lists selectors for AssignOp, ., ->, and ;, but has no named rows for them.
    style_tags(
        [
            (
                "typedef struct union enum class typename decltype auto template operator friend noexcept namespace using requires concept import export module __attribute__ __declspec __based",
                DefinitionKeyword,
            ),
            (
                "extern MsCallModifier MsPointerModifier extern static register thread_local inline const volatile restrict _Atomic mutable constexpr constinit consteval virtual explicit VirtualSpecifier Access",
                Modifier,
            ),
            (
                "if else switch for while do case default return break continue goto throw try catch co_return co_yield co_await",
                ControlKeyword,
            ),
            ("new sizeof delete static_assert", OperatorKeyword),
            ("NULL nullptr", Null),
            ("this", SelfName),
            ("True False", Bool),
            ("TypeSize PrimitiveType", StandardType),
            ("TypeIdentifier", Type),
            ("FieldIdentifier", Property),
            ("CallExpression/FieldExpression/FieldIdentifier", FunctionProperty),
            ("ModuleName/Identifier", Namespace),
            ("PartitionName StatementIdentifier", Label),
            ("Identifier DestructorName", Variable),
            ("CallExpression/Identifier CallExpression/ScopedIdentifier/Identifier", FunctionVariable),
            ("FunctionDeclarator/Identifier FunctionDeclarator/DestructorName", FunctionDefinition),
            ("NamespaceIdentifier", Namespace),
            ("OperatorName", Operator),
            ("ArithOp", Arithmetic),
            ("LogicOp", Logic),
            ("BitOp", Bitwise),
            ("CompareOp", Compare),
            ("AssignOp", Assign),
            ("UpdateOp", Update),
            ("LineComment", LineComment),
            ("BlockComment", BlockComment),
            ("Number", Number),
            ("String", String),
            ("RawString SystemLibString", SpecialString),
            ("CharLiteral", Character),
            ("EscapeSequence", Escape),
            ("UserDefinedLiteral/Identifier", Literal),
            ("PreprocArg", Meta),
            (
                "PreprocDirectiveName #include #ifdef #ifndef #if #define #else #endif #elif",
                ProcessingInstruction,
            ),
            ("MacroName", Macro),
            ("( )", Paren),
            ("[ ]", SquareBracket),
            ("{ }", Brace),
            ("< >", AngleBracket),
            (". ->", Dereference),
            (", ;", Separator),
        ]
        .map(|(selector, tag)| (selector, tag.tags().to_vec())),
    )
    .expect("valid pinned C++ style selectors")
}

pub(super) fn configured(doc: &CppDocument) -> Option<ConfiguredHighlights> {
    (doc.parse_kind != super::parser::ParseKind::Fallback
        && doc
            .node_types
            .has_different_styles(super::stock_node_types())
        && ordered_tree(doc))
    .then(|| ConfiguredHighlights::build(doc.root()))
}

fn ordered_tree(doc: &CppDocument) -> bool {
    let source = doc.text().as_str();
    doc.nodes.iter().all(|node| {
        doc.node_types
            .get(node.term)
            .is_some_and(|row| !row.is_anonymous())
            && source.get(node.range.clone()).is_some()
            && !splits_crlf(source, node.range.start)
            && !splits_crlf(source, node.range.end)
            && {
                let mut end = node.range.start;
                node.children.iter().all(|&id| {
                    let range = &doc.nodes[id].range;
                    let ordered = end <= range.start && range.end <= node.range.end;
                    end = range.end;
                    ordered
                })
            }
    })
}

fn style(node: CppNode<'_>) -> Option<Tag> {
    let parent = || node.parent().map(CppNode::kind);
    let grandparent = || node.parent()?.parent().map(CppNode::kind);
    Some(match node.kind() {
        Typedef
        | StructKeyword
        | UnionKeyword
        | EnumKeyword
        | ClassKeyword
        | Typename
        | DecltypeKeyword
        | Auto
        | Template
        | Operator
        | Friend
        | NoexceptKeyword
        | Namespace
        | Using
        | Requires
        | Concept
        | Import
        | Export
        | Module
        | DoubleUnderscoreAttribute
        | DoubleUnderscoreDeclspec
        | DoubleUnderscoreBased => Tag::DefinitionKeyword,
        Extern | MsCallModifier | MsPointerModifier | Static | Register | ThreadLocal | Inline
        | Const | Volatile | Restrict | UnderscoreAtomic | Mutable | Constexpr | Constinit
        | Consteval | Virtual | Explicit | VirtualSpecifier | Access => Tag::Modifier,
        If | Else | Switch | For | While | Do | Case | Default | Return | Break | Continue
        | Goto | Throw | Try | Catch | CoReturn | CoYield | CoAwait => Tag::ControlKeyword,
        New | Sizeof | Delete | StaticAssert => Tag::OperatorKeyword,
        Null | Nullptr => Tag::Null,
        This => Tag::SelfName,
        True | False => Tag::Bool,
        TypeSize | PrimitiveType => Tag::StandardType,
        TypeIdentifier => Tag::Type,
        FieldIdentifier
            if parent() == Some(FieldExpression) && grandparent() == Some(CallExpression) =>
        {
            Tag::FunctionProperty
        }
        FieldIdentifier => Tag::Property,
        Identifier if parent() == Some(ModuleName) => Tag::Namespace,
        PartitionName | StatementIdentifier => Tag::Label,
        Identifier
            if parent() == Some(CallExpression)
                || (parent() == Some(ScopedIdentifier)
                    && grandparent() == Some(CallExpression)) =>
        {
            Tag::FunctionVariable
        }
        Identifier | DestructorName if parent() == Some(FunctionDeclarator) => {
            Tag::FunctionDefinition
        }
        Identifier if parent() == Some(UserDefinedLiteral) => Tag::Literal,
        Identifier | DestructorName => Tag::Variable,
        NamespaceIdentifier => Tag::Namespace,
        OperatorName => Tag::Operator,
        ArithOp => Tag::Arithmetic,
        LogicOp => Tag::Logic,
        BitOp => Tag::Bitwise,
        CompareOp => Tag::Compare,
        UpdateOp => Tag::Update,
        LineComment => Tag::LineComment,
        BlockComment => Tag::BlockComment,
        Number => Tag::Number,
        String => Tag::String,
        RawString | SystemLibString => Tag::SpecialString,
        CharLiteral => Tag::Character,
        EscapeSequence => Tag::Escape,
        PreprocArg => Tag::Meta,
        PreprocDirectiveName | HashInclude | HashIfdef | HashIfndef | HashIf | HashDefine
        | HashElse | HashEndif | HashElif => Tag::ProcessingInstruction,
        MacroName => Tag::Macro,
        OpenParen | CloseParen => Tag::Paren,
        OpenBracket | CloseBracket => Tag::SquareBracket,
        OpenBrace | CloseBrace => Tag::Brace,
        OpenAngle | CloseAngle => Tag::AngleBracket,
        Comma => Tag::Separator,
        _ => return None,
    })
}

pub(super) fn collect(root: CppNode<'_>) -> Vec<HighlightSpan<'static>> {
    enum Event<'a> {
        Enter(CppNode<'a>),
        Restore(usize, Option<Tag>),
    }
    let mut spans = Vec::new();
    let mut active = None::<Tag>;
    let mut start = 0;
    let mut pending = vec![Event::Enter(root)];
    while let Some(event) = pending.pop() {
        let (at, next) = match event {
            Event::Enter(node) => {
                let range = node.range();
                if range.is_empty() {
                    continue;
                }
                let next = style(node);
                for child in node.children().rev() {
                    if !child.range().is_empty() {
                        pending.push(Event::Restore(child.data().range.end, next));
                        pending.push(Event::Enter(child));
                    }
                }
                (range.start, next)
            }
            Event::Restore(at, next) => (at, next),
        };
        if active != next {
            if let Some(tag) = active
                && start < at
            {
                spans.push(HighlightSpan {
                    range: start..at,
                    tags: tag.tags(),
                });
            }
            start = at;
            active = next;
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Text;
    use crate::language::cpp::{Node, parser, stock_node_types};

    #[test]
    fn cpp_configured_highlights_keep_stock_on_unverified_or_overlapping_rows() {
        let rows = stock_node_types().extend(&[style_tags([(
            "Identifier",
            vec![HighlightTag::new("keyword")],
        )])
        .unwrap()]);
        let text = Text::new("int a; int b;");
        let range = 0..text.len();
        for kind in [parser::ParseKind::Fallback, parser::ParseKind::Recovered] {
            let (mut nodes, parsed, _) = parser::parse(text.as_str(), None, true);
            assert_eq!(parsed, parser::ParseKind::Complete);
            if kind == parser::ParseKind::Fallback {
                // The local parser can add an error marker not produced by the grammar.
                let id = nodes.len();
                nodes[0].children.push(id);
                nodes.push(Node {
                    term: 0,
                    range: range.end..range.end,
                    parent: Some(0),
                    children: Vec::new(),
                });
            } else {
                // These sibling ranges overlap, although both terms are genuine.
                let [left, right] = nodes[0].children[..] else {
                    panic!("two declarations")
                };
                nodes[right].range.start = nodes[left].range.end - 1;
            }
            let doc = CppDocument::from_parse(text.clone(), nodes, kind, None, true);
            let stock = doc.highlights.clone();
            assert!(!stock.is_empty());
            let doc = doc.with_node_types(rows.clone());
            let actual: Vec<_> = doc.highlights(range.clone()).unwrap().collect();
            assert_eq!(actual, stock, "{kind:?}");
        }
    }
}
