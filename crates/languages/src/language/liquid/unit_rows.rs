use std::sync::{Arc, LazyLock};

use codemirror_commands::utf16::CommentTokens;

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

use super::{LINE_COMMENT, tables};

pub(crate) fn stock_facet() -> &'static LanguageFacet {
    static FACET: LazyLock<LanguageFacet> = LazyLock::new(|| {
        LanguageFacet::with_utf16_default(
            None,
            Some(
                LanguageData::default()
                    .with(
                        "commentTokens",
                        CommentTokens {
                            line: Some(LINE_COMMENT.encode_utf16().collect()),
                            block: None,
                        },
                    )
                    .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool),
            ),
        )
    });
    &FACET
}

fn indent_on_input(prefix: &[u16]) -> bool {
    indent_trigger(prefix, &[b"end", b"elsif", b"else", b"when", b""])
}

pub(crate) fn stock_rows() -> NodeTypes {
    let top = tables::TOP_RULE[1];
    let tag: LrUnitIndent = Arc::new(tag_indent);
    let block = block_indent(&[]);
    let conditional = block_indent(&[b"endif", b"else", b"elsif"]);
    let case = block_indent(&[b"endcase", b"when"]);
    let fold: LrUnitFold = Arc::new(|node, _| block_fold(node, false));
    NodeTypes::new(tables::NODE_NAMES, tables::REPEAT_NODE_COUNT, top, &[0, 6], |term, name, props| {
        if matches!(term, 11 | 12 | 15 | 16 | 20 | 24 | 26..=32) {
            props.insert(&GROUP, vec!["Expression".into()]);
        }
        match term {
            1 => props.insert(&CLOSED_BY, vec!["}}".into()]),
            2..=5 => props.insert(&CLOSED_BY, vec!["%}".into()]),
            9 => props.insert(&OPENED_BY, vec!["{{".into()]),
            22 => props.insert(&OPENED_BY, vec!["(".into()]),
            23 => props.insert(&CLOSED_BY, vec![")".into()]),
            42 => props.insert(&OPENED_BY, vec!["{%".into()]),
            _ if term == top => props.insert(&LANGUAGE_DATA, Some(stock_facet().clone())),
            _ => {}
        }
        let indent = match name {
            "Tag" => Some(&tag),
            "IfDirective" => Some(&conditional),
            "CaseDirective" => Some(&case),
            // The pin names TablerowDirective, but the grammar has TableDirective.
            "UnlessDirective" | "ForDirective" | "CaptureDirective" => Some(&block),
            _ => None,
        };
        if let Some(indent) = indent {
            props.insert(&UNIT_INDENT, Some(indent.clone()));
        }
        if matches!(name, "UnlessDirective" | "ForDirective" | "CaptureDirective" | "IfDirective" | "CaseDirective" | "RawDirective" | "Comment") {
            props.insert(&UNIT_FOLD, Some(fold.clone()));
        }
    })
    .extend(&[style_tags([
        ("cycle comment endcomment raw endraw echo increment decrement liquid in with as", "keyword"),
        ("empty forloop tablerowloop", "atom"),
        ("if elsif else endif unless endunless case endcase for endfor tablerow endtablerow break continue", "controlKeyword"),
        ("assign capture endcapture", "definitionKeyword"),
        ("contains", "operatorKeyword"),
        ("render include", "moduleKeyword"),
        ("VariableName", "variableName"),
        ("TagName", "keyword"),
        ("FilterName", "variableName"),
        ("PropertyName", "propertyName"),
        ("ParameterName", "attributeName"),
        ("CompareOp", "compareOperator"),
        ("AssignOp", "definitionOperator"),
        ("LogicOp", "logicOperator"),
        ("NumberLiteral", "number"),
        ("StringLiteral", "string"),
        ("BooleanLiteral", "bool"),
        ("InlineComment", "lineComment"),
        ("CommentText", "blockComment"),
        ("{% %} {{ }}", "brace"),
        ("[ ]", "bracket"),
        ("( )", "paren"),
        (".", "derefOperator"),
        (", .. : |", "punctuation"),
    ].map(|(selector, name)| {
        let mut tag = HighlightTag::new(name);
        if selector == "FilterName" {
            tag = tag.with_modifier(TagModifier::Function);
        }
        (selector, vec![tag])
    })).expect("stock Liquid style selectors")])
}
