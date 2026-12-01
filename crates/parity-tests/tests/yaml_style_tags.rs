use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Transaction,
    language::{
        HighlightSpan, HighlightTag, TagModifier,
        lezer::{CLOSED_BY, OPENED_BY, SyntaxTree, style_tags},
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{NativeSyntax, YamlLanguage, attached_language_snapshot, yaml_language},
};
use serde_json::{Value, json};

fn configured() -> YamlLanguage {
    yaml_language()
        .with_node_props(&[style_tags([
            ("BlockMapping/...", vec![HighlightTag::new("emphasis")]),
            ("FlowSequence!", vec![HighlightTag::new("string")]),
            ("Key/Literal", vec![HighlightTag::new("keyword")]),
            ("Comment", vec![]),
        ])
        .unwrap()])
        .configure(None, Some("styled-yaml"))
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn tags(names: &[HighlightTag]) -> Vec<String> {
    names
        .iter()
        .map(|tag| {
            if tag.modifiers().contains(&TagModifier::Definition) {
                format!("{}.definition", tag.name())
            } else if tag.modifiers().contains(&TagModifier::Special) {
                format!("{}.special", tag.name())
            } else {
                tag.name().to_owned()
            }
        })
        .collect()
}

fn colors<'a>(spans: impl Iterator<Item = HighlightSpan<'a>>) -> Value {
    let mut colors = Vec::<(usize, usize, String)>::new();
    for span in spans {
        let style = tags(span.tags).join(" ");
        if let Some(last) = colors.last_mut()
            && last.1 == span.range.start
            && last.2 == style
        {
            last.1 = span.range.end;
        } else {
            colors.push((span.range.start, span.range.end, style));
        }
    }
    json!(colors)
}

fn rules(tree: &SyntaxTree) -> Value {
    let mut result = Vec::new();
    let mut nodes = vec![(tree.root(), Vec::<&str>::new())];
    while let Some((node, mut ancestors)) = nodes.pop() {
        if let Some(style) = node.style_tags(&ancestors) {
            let range = node.range();
            result.push(json!([
                node.term(),
                range.start,
                range.end,
                tags(style.tags),
                style.inherit,
                style.opaque
            ]));
        }
        ancestors.push(node.name());
        nodes.extend(
            node.children()
                .rev()
                .map(|child| (child, ancestors.clone())),
        );
    }
    json!(result)
}

#[test]
fn raw_yaml_rules_and_configured_styles_match_pinned_rows_and_edits() {
    let stock = yaml_language();
    let configured = configured();
    for line in include_str!("fixtures/yaml_style_tags.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["type"] == "rows" {
            let found = stock
                .node_types()
                .filter_map(|node| {
                    let opened = node.prop(&OPENED_BY);
                    let closed = node.prop(&CLOSED_BY);
                    (opened.is_some() || closed.is_some())
                        .then(|| json!([node.term(), node.name(), opened, closed]))
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(found), row["rows"]);
            continue;
        }
        let mode = row["mode"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let changes = ChangeSet::single(Change::new(
            byte(&row["edit"][0])..byte(&row["edit"][1]),
            row["edit"][2].as_str().unwrap(),
        ))
        .unwrap();
        if mode == "wrapper" {
            let field = YamlFrontmatterLanguage::with_yaml(configured.clone())
                .state_field(Extension::default());
            let mut state = EditorState::with_extensions(source, field.extension()).unwrap();
            let snapshot = |state: &EditorState| state.context().field(&field).unwrap().unwrap();
            let old = snapshot(&state);
            let before = colors(
                old.as_ref()
                    .as_ref()
                    .unwrap()
                    .highlights(0..source.len())
                    .unwrap(),
            );
            assert_eq!(before, row["beforeStyles"], "{mode}");
            state.update(Transaction::new(changes)).unwrap();
            let current = snapshot(&state);
            assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
            assert_eq!(
                colors(
                    current
                        .as_ref()
                        .as_ref()
                        .unwrap()
                        .highlights(0..state.text().len())
                        .unwrap()
                ),
                row["afterStyles"],
                "{mode}"
            );
            assert_eq!(
                colors(
                    old.as_ref()
                        .as_ref()
                        .unwrap()
                        .highlights(0..source.len())
                        .unwrap()
                ),
                before
            );
        } else {
            let language = if mode == "stock" { stock } else { &configured };
            assert_eq!(
                rules(&language.parse(source).unwrap()),
                row["rules"],
                "{mode}"
            );
            let mut state = EditorState::with_extensions(source, language.extension()).unwrap();
            let snapshots = |state: &EditorState| {
                let snapshot = attached_language_snapshot(state).unwrap();
                let NativeSyntax::Yaml(doc) = snapshot.syntax() else {
                    panic!("expected YAML")
                };
                colors(doc.highlights(0..doc.text().len()).unwrap())
            };
            let old = state.clone();
            assert_eq!(snapshots(&state), row["beforeStyles"], "{mode}");
            state.update(Transaction::new(changes)).unwrap();
            assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
            assert_eq!(snapshots(&state), row["afterStyles"], "{mode}");
            assert_eq!(snapshots(&old), row["beforeStyles"], "{mode}");
        }
    }
}
