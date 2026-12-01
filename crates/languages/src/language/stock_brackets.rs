use crate::{
    Assoc, EditorState, Extension,
    language::{
        brackets::{
            BracketDirection, BracketMatch, BracketMatchContext, BracketMatchDecision,
            BracketMates, bracket_match_provider, bracket_pairs, directional_bracket_near_text,
            named_delimiter,
        },
        lezer::{CLOSED_BY, LrPublication, LrSyntaxNode, NodeType, OPENED_BY, match_lr_marked},
        markdown::markdown_snapshot,
        wast::WastPublication,
        yaml::frontmatter_language::YamlFrontmatterDocument,
    },
    language_data::{NativeSyntax, attached_language_snapshot},
};

pub(crate) fn tracked_bracket_provider() -> Extension {
    bracket_match_provider(|state, context, head| {
        let config = context.config();
        let document = attached_language_snapshot(state);
        let (syntax, output) = if let Some(document) = &document {
            (document.syntax(), None)
        } else {
            if let Some((wast, lines)) = WastPublication::syntax_lines(state) {
                if !wast.output.covers(head, state.text().len()) {
                    return BracketMatchDecision::Defer;
                }
                return BracketMatchDecision::Handled(wast.bracket_near(
                    state.text(),
                    lines,
                    head,
                    config,
                ));
            }
            let Some((syntax, output)) = LrPublication::editor_syntax(state) else {
                return BracketMatchDecision::Defer;
            };
            if !output.covers(head, state.text().len()) {
                return BracketMatchDecision::Defer;
            }
            (syntax, Some(output))
        };
        let found = match syntax {
            NativeSyntax::Cpp(doc) => doc.bracket_near_with_config(head, config),
            NativeSyntax::Go(doc) => doc.bracket_near_with_config(head, config),
            NativeSyntax::Java(doc) => doc.bracket_near_with_config(head, config),
            NativeSyntax::Json(doc) => doc.bracket_near_with_config(head, config),
            NativeSyntax::LezerGrammar(doc) => doc.bracket_near_with_config(head, config),
            NativeSyntax::Rust(doc) => doc.bracket_near_with_config(head, config),
            NativeSyntax::Wast(doc) => doc.bracket_near_with_config(head, config),
            NativeSyntax::Xml(doc) => doc.bracket_near_with_config(head, config),
            NativeSyntax::Yaml(doc) if doc.service_root().is_some() => {
                doc.bracket_near_with_config(head, config)
            }
            _ => return BracketMatchDecision::Defer,
        };
        BracketMatchDecision::Handled(found.filter(|hit| {
            output.is_none_or(|output| {
                let covers = |end| output.covers(end, state.text().len());
                covers(hit.start.end) && hit.end.as_ref().is_none_or(|end| covers(end.end))
            })
        }))
    })
}

pub(crate) fn markdown_bracket_provider() -> Extension {
    bracket_match_provider(|state, context, head| {
        // A synchronous native snapshot takes precedence over installed Markdown.
        if attached_language_snapshot(state).is_some() {
            return BracketMatchDecision::Defer;
        }
        let Some(markdown) = markdown_snapshot(state).filter(|doc| doc.has_markdown_lr_mounts())
        else {
            return BracketMatchDecision::Defer;
        };
        BracketMatchDecision::Handled(mounted_bracket_near(state, context, head, |at, side| {
            markdown.markdown_lr_bracket_node(at, side)
        }))
    })
}

pub(in crate::language) fn yaml_frontmatter_bracket_provider() -> Extension {
    bracket_match_provider(|state, context, head| {
        if attached_language_snapshot(state).is_some() {
            return BracketMatchDecision::Defer;
        }
        let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) else {
            return BracketMatchDecision::Defer;
        };
        let Some(document) = snapshot.as_ref().as_ref() else {
            return BracketMatchDecision::Defer;
        };
        if let NativeSyntax::Python(python) = document.body() {
            let body = document.body_range();
            if !body.is_empty() && (body.start..=body.end).contains(&head) {
                return BracketMatchDecision::Handled(python.bracket_near_in_body(
                    state.text(),
                    body.start,
                    context,
                    head,
                ));
            }
        }
        let node_at = |at, side| document.bracket_node(at, side);
        if node_at(head, Assoc::Before).is_none() && node_at(head, Assoc::After).is_none() {
            return BracketMatchDecision::Defer;
        }
        BracketMatchDecision::Handled(mounted_bracket_near(state, context, head, node_at))
    })
}

fn mounted_bracket_near<'a>(
    state: &EditorState,
    context: &BracketMatchContext<'_>,
    head: usize,
    node_at: impl Fn(usize, Assoc) -> Option<LrSyntaxNode<'a>>,
) -> Option<BracketMatch> {
    let text = state.text();
    let config = context.config();
    let pairs = bracket_pairs(config);
    directional_bracket_near_text(text, head, config.after_cursor, |pos, dir| {
        let side = if dir == BracketDirection::Forward {
            Assoc::After
        } else {
            Assoc::Before
        };
        let node = node_at(pos, side);
        if let Some(node) = node
            && let Some(hit) = match_lr_marked(state.text(), node, pos, dir, pairs)
        {
            return Some(hit);
        }
        context
            .scan(pos, dir, |at| {
                if text.splits_raw_crlf(at) {
                    return false;
                }
                match (node, node_at(at, Assoc::After)) {
                    (Some(start), Some(next)) => start.same_mounted_bracket_type(next),
                    (None, None) => true,
                    _ => false,
                }
            })
            .filter(|hit| {
                !text.splits_raw_crlf(hit.start.start) && !text.splits_raw_crlf(hit.start.end)
            })
    })
}

pub(crate) fn node_delimiter<'a>(
    row: &'a NodeType,
    direction: BracketDirection,
    pairs: &'a str,
) -> Option<BracketMates<'a>> {
    let key = if direction == BracketDirection::Forward {
        &CLOSED_BY
    } else {
        &OPENED_BY
    };
    if let Some(names) = row.prop(key) {
        return Some(BracketMates::Configured(names));
    }
    named_delimiter(row.name(), direction, pairs).map(Into::into)
}
