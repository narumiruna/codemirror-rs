// Properties from @lezer/python 1.1.20 and @codemirror/lang-python 6.2.1.
use std::sync::{Arc, LazyLock};

use codemirror_commands::utf16::CommentTokens;

use crate::{
    LanguageData,
    autocomplete::brackets::utf16::CloseBracketData,
    language::{
        lezer::{
            CLOSED_BY, GROUP, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, LrUnitFold,
            NodeTypes, OPENED_BY, UNIT_FOLD, UNIT_INDENT, stock_unit_fold,
        },
        utf16::is_indent_whitespace,
    },
};

use super::{CLOSE_BRACKETS, LINE_COMMENT, STRING_PREFIXES, highlight, tables, unit_indent};

pub(super) const TOP: u16 = tables::TOP_RULE[1];

pub(super) fn stock_rows() -> NodeTypes {
    NodeTypes::new(
        tables::NODE_NAMES,
        tables::REPEAT_NODE_COUNT,
        TOP,
        &[0, 4],
        |term, name, props| {
            if let Some(rule) = unit_indent::strategy(name) {
                props.insert(&UNIT_INDENT, Some(rule));
            }
            if let Some(rule) = fold(name) {
                props.insert(&UNIT_FOLD, Some(rule));
            }
            if term == TOP {
                props.insert(&LANGUAGE_DATA, Some(stock_facet().clone()));
            }
            if matches!(term, 4 | 71 | 72 | 73 | 77) {
                props.insert(&ISOLATE, Some(Isolation::Auto));
            }
            let groups: &[_] = match term {
                6 | 85 | 87 | 88 | 90 | 92 | 94 | 96 | 98 | 99 | 100 | 102 | 105 | 108 | 110 => {
                    &["Statement", "Statement"]
                }
                8 | 18 | 21 | 25 | 40 | 49 | 50 | 56 | 57 | 60 | 61 | 62 | 63 | 64 | 67 | 70
                | 71 | 72 | 79 | 80 | 81 | 82 => &["Expression"],
                114 | 116 | 119 | 121 | 122 | 126 | 128 | 133 | 135 | 138 => &["Statement"],
                143 | 144 | 147 | 148 | 150 | 151 | 152 | 153 | 154 => &["Pattern"],
                _ => &[],
            };
            if !groups.is_empty() {
                props.insert(&GROUP, groups.iter().map(|&group| group.into()).collect());
            }
            match term {
                23 => props.insert(&OPENED_BY, vec!["(".into()]),
                24 => props.insert(&CLOSED_BY, vec![")".into()]),
                54 => props.insert(&OPENED_BY, vec!["[".into()]),
                55 => props.insert(&CLOSED_BY, vec!["]".into()]),
                58 => props.insert(&OPENED_BY, vec!["{".into()]),
                59 => props.insert(&CLOSED_BY, vec!["}".into()]),
                _ => (),
            }
        },
    )
    .extend(&[highlight::stock_style_tags()])
}

fn fold(name: &str) -> Option<LrUnitFold> {
    match name {
        "ArrayExpression" | "DictionaryExpression" | "SetExpression" | "TupleExpression" => {
            Some(stock_unit_fold())
        }
        "Body" => Some(Arc::new(|node, state| {
            let range = node.range();
            Some(range.start + 1..range.end - usize::from(range.end != state.text().len()))
        })),
        "String" | "FormatString" => Some(Arc::new(|node, state| {
            let range = node.range();
            Some(state.text().line_at(range.start)?.range.end..range.end)
        })),
        _ => None,
    }
}

pub(super) fn stock_facet() -> &'static LanguageFacet {
    static FACET: LazyLock<LanguageFacet> = LazyLock::new(|| {
        let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        LanguageFacet::with_utf16_default(
            None,
            Some(
                LanguageData::default()
                    .with(
                        "commentTokens",
                        CommentTokens {
                            line: Some(units(LINE_COMMENT)),
                            block: None,
                        },
                    )
                    .with(
                        "closeBrackets",
                        CloseBracketData {
                            brackets: Some(CLOSE_BRACKETS.into_iter().map(units).collect()),
                            string_prefixes: STRING_PREFIXES.into_iter().map(units).collect(),
                            ..Default::default()
                        },
                    )
                    .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool),
            ),
        )
    });
    &FACET
}

pub(super) fn trim_space(text: &[u16]) -> &[u16] {
    let trim = text
        .iter()
        .take_while(|&&unit| is_indent_whitespace(unit))
        .count();
    &text[trim..]
}

fn indent_on_input(prefix: &[u16]) -> bool {
    let prefix = trim_space(prefix);
    if ["}", "]", ")", "else:", "elif ", "except ", "finally:"]
        .iter()
        .any(|text| prefix.iter().copied().eq(text.encode_utf16()))
    {
        return true;
    }
    const CASE: &[u16] = &[0x63, 0x61, 0x73, 0x65];
    prefix.strip_prefix(CASE).is_some_and(|rest| {
        rest.first().is_some_and(|&unit| is_indent_whitespace(unit))
            && !rest.strip_suffix(&[0x3a]).unwrap_or(rest).contains(&0x3a)
    })
}
