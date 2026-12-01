use super::{
    super::lezer::{ConfiguredHighlights, NodePropSource, style_tags},
    YamlDocument,
    YamlNodeKind::*,
};

pub(super) fn stock_style_tags() -> NodePropSource {
    style_tags(
        [
            ("DirectiveName", DirectiveName),
            ("DirectiveContent", DirectiveContent),
            ("DirectiveEnd DocEnd", DocEnd),
            ("QuotedLiteral", QuotedLiteral),
            ("BlockLiteralHeader", BlockLiteralHeader),
            ("BlockLiteralContent Literal", Literal),
            ("Anchor Alias", Anchor),
            ("Tag", Tag),
            ("Comment", Comment),
            (": , -", Colon),
            ("?", Question),
            ("[ ]", OpenBracket),
            ("{ }", OpenBrace),
        ]
        .map(|(selector, kind)| (selector, kind.highlight(false).unwrap().to_vec()))
        .into_iter()
        .chain([(
            "Key/Literal Key/QuotedLiteral",
            Literal.highlight(true).unwrap().to_vec(),
        )]),
    )
    .expect("valid pinned YAML style selectors")
}

pub(super) fn configured(doc: &YamlDocument) -> Option<ConfiguredHighlights> {
    if !doc
        .node_types()
        .has_different_styles(super::stock_node_types())
    {
        return None;
    }
    Some(ConfiguredHighlights::build(doc.service_root()?))
}
