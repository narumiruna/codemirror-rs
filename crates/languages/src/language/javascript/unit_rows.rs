// Typed properties from @lezer/javascript 1.5.7 and @codemirror/lang-javascript 6.2.5.
use std::sync::{Arc, LazyLock};

use codemirror_commands::utf16::CommentTokens;
use codemirror_syntax::javascript::{NODE_NAMES, REPEAT_NODE_COUNT, STATEMENTS};

use crate::{
    LanguageData,
    autocomplete::brackets::utf16::CloseBracketData,
    language::{
        HighlightTag, TagModifier,
        lezer::{
            CLOSED_BY, GROUP, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, LrUnitFold,
            NodeTypes, OPENED_BY, UNIT_FOLD, UNIT_INDENT, stock_unit_comment_fold, stock_unit_fold,
            style_tags,
        },
    },
};

use super::{
    BLOCK_COMMENT, CLOSE_BRACKETS, JSX_BLOCK_COMMENT, LINE_COMMENT, WORD_CHARS, unit_indent,
};

pub(super) const SCRIPT: u16 = 7;
const TOPS: &[u16] = &[SCRIPT, 277, 278];

pub(super) fn stock_rows() -> NodeTypes {
    NodeTypes::with_tops(
        NODE_NAMES,
        REPEAT_NODE_COUNT,
        TOPS,
        &[0, 5, 6, 279],
        |term, name, props| {
            let group = match term {
                _ if STATEMENTS.contains(&term) => Some("Statement"),
                13 | 14 | 32 | 35 | 36 | 42 | 51 | 54 | 55 | 57 | 62 | 70 | 72 | 76 | 80 | 82
                | 84 | 85 | 110 | 111 | 121 | 122 | 137 | 140 | 142 | 143 | 144 | 145 | 146
                | 148 | 149 | 168 | 170 | 172 => Some("Expression"),
                31 | 33 | 37 | 41 | 43 | 45 | 174 | 176 | 178 | 179 | 181 | 182 | 183 | 185
                | 186 | 187 | 189 | 190 | 191 | 202 | 204 | 206 | 207 => Some("Type"),
                88 | 103 | 109 => Some("ClassItem"),
                _ => None,
            };
            if let Some(group) = group {
                props.insert(&GROUP, vec![group.into()]);
            }
            match term {
                23 => props.insert(&OPENED_BY, vec!["<".into()]),
                38 => props.insert(&OPENED_BY, vec!["InterpolationStart".into()]),
                56 => props.insert(&OPENED_BY, vec!["[".into()]),
                60 => props.insert(&OPENED_BY, vec!["{".into()]),
                73 => props.insert(&OPENED_BY, vec!["(".into()]),
                161 => props.insert(&OPENED_BY, vec!["JSXStartCloseTag".into()]),
                24 | 169 => props.insert(&CLOSED_BY, vec![">".into()]),
                40 => props.insert(&CLOSED_BY, vec!["InterpolationEnd".into()]),
                50 => props.insert(&CLOSED_BY, vec!["]".into()]),
                61 => props.insert(&CLOSED_BY, vec!["}".into()]),
                74 => props.insert(&CLOSED_BY, vec![")".into()]),
                166 => props.insert(&CLOSED_BY, vec!["JSXEndTag".into()]),
                _ => (),
            }
            if matches!(term, 5 | 6 | 14 | 37 | 39 | 51 | 53 | 55) {
                props.insert(&ISOLATE, Some(Isolation::Auto));
            }
            if TOPS.contains(&term) {
                props.insert(&LANGUAGE_DATA, Some(stock_facet().clone()));
            }
            if let Some(rule) = fold(name) {
                props.insert(&UNIT_FOLD, Some(rule));
            }
            if let Some(rule) = unit_indent::strategy(name, group) {
                props.insert(&UNIT_INDENT, Some(rule));
            }
        },
    )
    .extend(&[stock_styles()])
}

fn fold(name: &str) -> Option<LrUnitFold> {
    Some(match name {
        "Block" | "ClassBody" | "SwitchBody" | "EnumBody" | "ObjectExpression"
        | "ArrayExpression" | "ObjectType" => stock_unit_fold(),
        "BlockComment" => stock_unit_comment_fold(),
        "JSXElement" => Arc::new(|node, _| {
            let open = node.children().next()?;
            let close = node.children().next_back()?;
            (open.name() != "JSXSelfClosingTag").then(|| {
                open.range().end..if close.is_error() {
                    node.range().end
                } else {
                    close.range().start
                }
            })
        }),
        "JSXSelfClosingTag" | "JSXOpenTag" => Arc::new(|node, _| {
            let name = node.children().nth(1)?;
            let close = node.children().next_back()?;
            (!name.is_error()).then(|| {
                name.range().end..if close.is_error() {
                    node.range().end
                } else {
                    close.range().start
                }
            })
        }),
        _ => return None,
    })
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub(super) fn stock_facet() -> &'static LanguageFacet {
    static FACET: LazyLock<LanguageFacet> = LazyLock::new(|| {
        LanguageFacet::with_utf16_default(
            None,
            Some(
                LanguageData::default()
                    .with(
                        "commentTokens",
                        CommentTokens {
                            line: Some(units(LINE_COMMENT)),
                            block: Some((units(BLOCK_COMMENT.0), units(BLOCK_COMMENT.1))),
                        },
                    )
                    .with(
                        "closeBrackets",
                        CloseBracketData {
                            brackets: Some(
                                CLOSE_BRACKETS
                                    .into_iter()
                                    .map(|ch| vec![ch as u16])
                                    .collect(),
                            ),
                            ..Default::default()
                        },
                    )
                    .with("wordChars", units(WORD_CHARS))
                    .with("indentOnInput", unit_indent::on_input as fn(&[u16]) -> bool),
            ),
        )
    });
    &FACET
}

pub(in crate::language) fn jsx_data() -> Arc<LanguageData> {
    static DATA: LazyLock<Arc<LanguageData>> = LazyLock::new(|| {
        Arc::new(LanguageData::default().with(
            "commentTokens",
            CommentTokens {
                line: None,
                block: Some((units(JSX_BLOCK_COMMENT.0), units(JSX_BLOCK_COMMENT.1))),
            },
        ))
    });
    DATA.clone()
}

fn stock_styles() -> crate::language::lezer::NodePropSource {
    use TagModifier::{Definition, Function, Special, Standard};
    style_tags([
        ("get set async static", "modifier", &[][..]),
        ("for while do if else switch try catch finally return throw break continue default case defer", "controlKeyword", &[]),
        ("in of await yield void typeof delete instanceof as satisfies", "operatorKeyword", &[]),
        ("let var const using function class extends", "definitionKeyword", &[]),
        ("import export from", "moduleKeyword", &[]),
        ("with debugger new", "keyword", &[]),
        ("TemplateString", "string", &[Special]),
        ("super", "atom", &[]),
        ("BooleanLiteral", "bool", &[]),
        ("this", "self", &[]),
        ("null", "null", &[]),
        ("Star", "modifier", &[]),
        ("VariableName", "variableName", &[]),
        ("CallExpression/VariableName TaggedTemplateExpression/VariableName", "variableName", &[Function]),
        ("VariableDefinition", "variableName", &[Definition]),
        ("Label", "labelName", &[]),
        ("PropertyName", "propertyName", &[]),
        ("PrivatePropertyName", "propertyName", &[Special]),
        ("CallExpression/MemberExpression/PropertyName", "propertyName", &[Function]),
        ("FunctionDeclaration/VariableDefinition", "variableName", &[Definition, Function]),
        ("ClassDeclaration/VariableDefinition", "className", &[Definition]),
        ("NewExpression/VariableName", "className", &[]),
        ("PropertyDefinition", "propertyName", &[Definition]),
        ("PrivatePropertyDefinition", "propertyName", &[Definition, Special]),
        ("UpdateOp", "updateOperator", &[]),
        ("LineComment Hashbang", "lineComment", &[]),
        ("BlockComment", "blockComment", &[]),
        ("Number", "number", &[]),
        ("String", "string", &[]),
        ("Escape", "escape", &[]),
        ("ArithOp", "arithmeticOperator", &[]),
        ("LogicOp", "logicOperator", &[]),
        ("BitOp", "bitwiseOperator", &[]),
        ("CompareOp", "compareOperator", &[]),
        ("RegExp", "regexp", &[]),
        ("Equals", "definitionOperator", &[]),
        ("Arrow", "punctuation", &[Function]),
        (": Spread", "punctuation", &[]),
        ("( )", "paren", &[]),
        ("[ ]", "squareBracket", &[]),
        ("{ }", "brace", &[]),
        ("InterpolationStart InterpolationEnd", "brace", &[Special]),
        (".", "derefOperator", &[]),
        (", ;", "separator", &[]),
        ("@", "meta", &[]),
        ("TypeName", "typeName", &[]),
        ("TypeDefinition", "typeName", &[Definition]),
        ("type enum interface implements namespace module declare", "definitionKeyword", &[]),
        ("abstract global Privacy readonly override", "modifier", &[]),
        ("is keyof unique infer asserts", "operatorKeyword", &[]),
        ("JSXAttributeValue", "attributeValue", &[]),
        ("JSXText", "content", &[]),
        ("JSXStartTag JSXStartCloseTag JSXSelfCloseEndTag JSXEndTag", "angleBracket", &[]),
        // The pin spells this selector differently from the grammar's JSXNamespacedName.
        ("JSXIdentifier JSXNameSpacedName", "tagName", &[]),
        ("JSXAttribute/JSXIdentifier JSXAttribute/JSXNameSpacedName", "attributeName", &[]),
        ("JSXBuiltin/JSXIdentifier", "tagName", &[Standard]),
    ].map(|(selector, name, modifiers)| {
        let tag = modifiers.iter().copied().fold(HighlightTag::new(name), HighlightTag::with_modifier);
        (selector, vec![tag])
    })).expect("valid pinned JavaScript style selectors")
}
