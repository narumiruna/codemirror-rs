use std::sync::{Arc, LazyLock};

use crate::{
    LanguageData,
    language::{
        HighlightTag, TagModifier,
        lezer::{
            CLOSED_BY, GROUP, LANGUAGE_DATA, LanguageFacet, LrUnitFold, LrUnitIndent, NodeTypes,
            OPENED_BY, UNIT_FOLD, UNIT_INDENT, style_tags,
        },
        template_units::{block_fold, block_indent, indent_trigger, tag_indent},
    },
};

use super::tables;

pub(crate) fn stock_facet() -> &'static LanguageFacet {
    static FACET: LazyLock<LanguageFacet> = LazyLock::new(|| {
        LanguageFacet::with_utf16_default(
            None,
            Some(
                LanguageData::default()
                    .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool),
            ),
        )
    });
    &FACET
}

fn indent_on_input(prefix: &[u16]) -> bool {
    indent_trigger(prefix, &[b"end", b"elif", b"else"])
}

pub(crate) fn stock_rows() -> NodeTypes {
    let top = tables::TOP_RULE[1];
    let tag: LrUnitIndent = Arc::new(tag_indent);
    let conditional = block_indent(&[b"endif", b"endfor", b"else", b"elif"]);
    let statement = block_indent(&[]);
    let fold: LrUnitFold = Arc::new(|node, _| block_fold(node, true));
    NodeTypes::new(tables::NODE_NAMES, tables::REPEAT_NODE_COUNT, top, &[0], |term, name, props| {
        let expression = matches!(term, 9 | 10 | 13 | 14 | 21 | 22 | 25 | 27 | 38 | 41..=45 | 49..=52);
        let is_statement = matches!(term, 53 | 64 | 71 | 77 | 84 | 92 | 97 | 102 | 107 | 114 | 119);
        if expression {
            props.insert(&GROUP, vec!["Expression".into()]);
        } else if is_statement {
            props.insert(&GROUP, vec!["Statement".into()]);
        }
        match term {
            1 => props.insert(&CLOSED_BY, vec!["}}".into()]),
            2 => props.insert(&CLOSED_BY, vec!["#}".into()]),
            3 | 4 => props.insert(&CLOSED_BY, vec!["%}".into()]),
            7 => props.insert(&OPENED_BY, vec!["{{".into()]),
            31 => props.insert(&OPENED_BY, vec!["(".into()]),
            32 => props.insert(&CLOSED_BY, vec![")".into()]),
            57 => props.insert(&OPENED_BY, vec!["{%".into()]),
            140 => props.insert(&OPENED_BY, vec!["{#".into()]),
            _ if term == top => props.insert(&LANGUAGE_DATA, Some(stock_facet().clone())),
            _ => {}
        }
        if let Some(indent) = match name {
            "Tag" => Some(&tag),
            "IfStatement" | "ForStatement" => Some(&conditional),
            _ if is_statement => Some(&statement),
            _ => None,
        } {
            props.insert(&UNIT_INDENT, Some(indent.clone()));
        }
        if is_statement || name == "Comment" {
            props.insert(&UNIT_FOLD, Some(fold.clone()));
        }
    })
    .extend(&[style_tags([
        ("TagName raw endraw filter endfilter as trans pluralize endtrans with endwith autoescape endautoescape", "keyword", None),
        ("required scoped recursive without context ignore missing", "modifier", None),
        ("self", "self", None),
        ("loop super", "variableName", Some(TagModifier::Standard)),
        ("if elif else endif for endfor call endcall", "controlKeyword", None),
        ("block endblock set endset macro endmacro import from include", "definitionKeyword", None),
        ("Comment/...", "blockComment", None),
        ("VariableName", "variableName", None),
        ("Definition", "variableName", Some(TagModifier::Definition)),
        ("PropertyName", "propertyName", None),
        ("FilterName", "variableName", Some(TagModifier::Special)),
        ("ArithOp", "arithmeticOperator", None),
        ("AssignOp", "definitionOperator", None),
        ("not and or", "logicOperator", None),
        ("CompareOp", "compareOperator", None),
        ("in is", "operatorKeyword", None),
        ("FilterOp ConcatOp", "operator", None),
        ("StringLiteral", "string", None),
        ("NumberLiteral", "number", None),
        ("BooleanLiteral", "bool", None),
        ("{% %} {# #} {{ }} { }", "brace", None),
        ("( )", "paren", None),
        (".", "derefOperator", None),
        (": ,", "punctuation", None),
    ].map(|(selector, name, modifier)| {
        let mut tag = HighlightTag::new(name);
        if let Some(modifier) = modifier {
            tag = tag.with_modifier(modifier);
        }
        (selector, vec![tag])
    })).expect("stock Jinja style selectors")])
}
