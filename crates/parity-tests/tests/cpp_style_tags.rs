use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Transaction,
    language::{HighlightSpan, HighlightTag, TagModifier, lezer::style_tags},
    language_data::{
        CppLanguage, NativeSyntax, SupportedDocument, attached_language_snapshot, cpp_language,
    },
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/cpp_style_tags.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn style(tag: &HighlightTag) -> String {
    let mut name = tag.name().to_owned();
    for modifier in tag.modifiers() {
        name.push_str(match modifier {
            TagModifier::Definition => ".definition",
            TagModifier::Function => ".function",
            TagModifier::Special => ".special",
            TagModifier::Standard => ".standard",
            _ => panic!("unexpected C++ tag modifier: {modifier:?}"),
        });
    }
    name
}

fn summarize<'a>(spans: impl IntoIterator<Item = HighlightSpan<'a>>) -> Value {
    let mut colors = Vec::<(usize, usize, String)>::new();
    for span in spans {
        let label = span.tags.iter().map(style).collect::<Vec<_>>().join(" ");
        if let Some(last) = colors.last_mut()
            && last.1 == span.range.start
            && last.2 == label
        {
            last.1 = span.range.end;
        } else {
            colors.push((span.range.start, span.range.end, label));
        }
    }
    json!(colors)
}

fn configured(stock: &CppLanguage) -> CppLanguage {
    stock.with_node_props(&[
        style_tags([
            ("CompoundStatement/...", vec![HighlightTag::new("meta")]),
            (
                "FunctionDeclarator/Identifier",
                vec![HighlightTag::new("tagName")],
            ),
            (
                "CallExpression/Identifier",
                vec![HighlightTag::new("namespace")],
            ),
            ("FieldIdentifier", vec![HighlightTag::new("attributeName")]),
            ("String!", vec![HighlightTag::new("keyword")]),
            ("LineComment", vec![]),
        ])
        .unwrap(),
        style_tags([(
            "FunctionDeclarator/Identifier",
            vec![
                HighlightTag::new("variableName").with_modifier(TagModifier::Definition),
                HighlightTag::new("keyword"),
            ],
        )])
        .unwrap(),
    ])
}

fn snapshot(state: &EditorState) -> Arc<SupportedDocument> {
    attached_language_snapshot(state).unwrap()
}

fn check_paint(doc: &SupportedDocument, range: Range<usize>, row: &Value, key: &str) {
    let actual = summarize(doc.highlights(range).unwrap());
    assert_eq!(actual, row[key], "{} {key}", row["label"]);
}

fn bytes(pair: &Value) -> Range<usize> {
    let byte = |n: usize| usize::try_from(pair[n].as_u64().unwrap()).unwrap();
    byte(0)..byte(1)
}

#[test]
fn cpp_raw_style_rows_match_both_pinned_parsers() {
    for row in fixture() {
        let source = row["source"].as_str().unwrap();
        let stock = cpp_language();
        for (language, key) in [(stock.clone(), "raw"), (configured(stock), "configuredRaw")] {
            let tree = language.parse(source).unwrap();
            let mut pending = vec![(tree.root(), Vec::new())];
            let mut selected = Vec::new();
            while let Some((node, mut parents)) = pending.pop() {
                if let Some(rule) = node.style_tags(&parents) {
                    selected.push(json!([
                        node.term(),
                        node.name(),
                        node.range().start,
                        node.range().end,
                        rule.tags.iter().map(style).collect::<Vec<_>>(),
                        rule.opaque,
                        rule.inherit
                    ]));
                }
                parents.push(node.name());
                pending.extend(node.children().rev().map(|node| (node, parents.clone())));
            }
            assert_eq!(json!(selected), row[key], "{} {key}", row["label"]);
        }
    }
}

#[test]
fn cpp_configured_paint_matches_pinned_edits_and_reconfiguration() {
    for row in fixture() {
        let source = row["source"].as_str().unwrap();
        let recovered = row["label"] == "ordered recovery";
        let stock = cpp_language().configure(Some(!recovered), None);
        let configured = configured(&stock);
        let slot = Compartment::new();
        let mut state =
            EditorState::with_extensions(source, slot.of(configured.extension())).unwrap();
        let stock_state = EditorState::with_extensions(source, stock.extension()).unwrap();
        let range = 0..source.len();
        check_paint(&snapshot(&stock_state), range.clone(), &row, "stock");
        let initial = snapshot(&state);
        let NativeSyntax::Cpp(cpp) = initial.syntax() else {
            panic!("C++ snapshot")
        };
        assert_eq!(cpp.is_recovered(), recovered);
        check_paint(&initial, range.clone(), &row, "pre");
        let clip = bytes(&row["clip"]);
        check_paint(&initial, clip.clone(), &row, "clipped");
        assert!(
            cpp.highlights(clip.start..clip.start)
                .unwrap()
                .next()
                .is_none()
        );
        assert!(cpp.highlights(clip.start + 1..clip.end).is_none());
        let retained = state.clone();
        let edit = &row["edit"];
        let at = bytes(edit);
        state
            .update(
                Transaction::default().with_selection(EditorSelection::single(at.start, at.start)),
            )
            .unwrap();
        assert!(Arc::ptr_eq(&initial, &snapshot(&state)));
        state
            .update(Transaction::new(
                ChangeSet::single(Change::new(at, edit[2].as_str().unwrap())).unwrap(),
            ))
            .unwrap();
        assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
        let edited = snapshot(&state);
        let after = 0..state.text().len();
        check_paint(&edited, after.clone(), &row, "post");
        for (language, key) in [(stock, "reset"), (configured, "post")] {
            state
                .update(
                    Transaction::default().with_effects([slot.reconfigure(language.extension())]),
                )
                .unwrap();
            check_paint(&snapshot(&state), after.clone(), &row, key);
        }
        check_paint(&edited, after, &row, "post");
        assert!(Arc::ptr_eq(&initial, &snapshot(&retained)));
        check_paint(&snapshot(&retained), range, &row, "pre");
    }
}
