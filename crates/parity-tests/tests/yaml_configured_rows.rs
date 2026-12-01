use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, Transaction,
    commands::CommentTokens,
    language::{
        BidiIsolateOptions, LanguageData,
        lezer::{ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeType, ParseError},
        yaml::{YamlDocument, frontmatter_language::YamlFrontmatterLanguage},
    },
    language_data::{NativeSyntax, YamlLanguage, attached_language_snapshot, yaml_language},
    view::{Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn properties(row: &NodeType, alternate: &LanguageFacet) -> Vec<Value> {
    let direction = match row.prop(&ISOLATE) {
        None => Some("absent"),
        Some(None) => None,
        Some(Some(Isolation::Auto)) => Some("auto"),
        Some(Some(Isolation::Ltr)) => Some("ltr"),
        Some(Some(Isolation::Rtl)) => Some("rtl"),
    };
    let facet = row
        .prop(&LANGUAGE_DATA)
        .and_then(Option::as_ref)
        .map(|facet| {
            if facet == yaml_language().data_facet() {
                "stock"
            } else {
                assert!(facet == alternate);
                "alternate"
            }
        });
    vec![
        json!(row.term()),
        json!(row.name()),
        json!(direction),
        json!(facet),
    ]
}

fn attached_rows(
    doc: &YamlDocument,
    origin: usize,
    types: &[&NodeType],
    alternate: &LanguageFacet,
) -> Vec<Vec<Value>> {
    let mut pending = vec![doc.root()];
    let mut rows = Vec::new();
    while let Some(node) = pending.pop() {
        let term = node.term().unwrap();
        let ty = doc.node_type(term).unwrap();
        assert!(std::ptr::eq(ty, types[usize::from(term)]));
        assert_eq!(ty.name(), node.kind().name());
        let range = node.range();
        let mut row = properties(ty, alternate);
        row.extend([json!(origin + range.start), json!(origin + range.end)]);
        rows.push(row);
        pending.extend(node.children().iter().rev());
    }
    rows
}

fn yaml(syntax: &NativeSyntax) -> &YamlDocument {
    let NativeSyntax::Yaml(doc) = syntax else {
        panic!("expected YAML syntax");
    };
    doc
}

fn marks(doc: &YamlDocument, origin: usize) -> Vec<(usize, usize, &'static str)> {
    doc.bidi_isolate_marks(
        &Viewport::complete(doc.text()),
        BidiIsolateOptions {
            always_isolate: true,
            ..BidiIsolateOptions::default()
        },
    )
    .unwrap()
    .iter(0)
    .map(|mark| {
        let direction = match mark.value.bidi_direction() {
            None => "auto",
            Some(Direction::Ltr) => "ltr",
            Some(Direction::Rtl) => "rtl",
        };
        (origin + mark.from, origin + mark.to, direction)
    })
    .collect()
}

fn probe(state: &EditorState, at: usize, side: Assoc) -> Value {
    json!([
        yaml_language().is_active_at(state, at, side),
        state.language_data_at::<&str>("probe", at, side),
        state
            .language_data_at::<CommentTokens>("commentTokens", at, side)
            .into_iter()
            .map(|tokens| tokens.line)
            .collect::<Vec<_>>()
    ])
}

fn configured(alternate: Option<LanguageFacet>) -> YamlLanguage {
    let strict = alternate.is_some();
    yaml_language()
        .with_node_props(&[ISOLATE.add(|row| match row.name() {
            "FlowSequence" => Some(Some(Isolation::Ltr)),
            "QuotedLiteral" => Some(Some(Isolation::Rtl)),
            "Comment" => Some(None),
            _ => None,
        })])
        .with_node_props(&[LANGUAGE_DATA.add(move |row| row.is_top().then(|| alternate.clone()))])
        .configure(Some(strict), Some("configured YAML"))
}

#[test]
fn configured_yaml_rows_match_the_pin_in_raw_attached_and_mounted_trees() {
    let stock = yaml_language();
    let stock_types: Vec<_> = stock.node_types().collect();
    let alternate = LanguageFacet::new(Some(
        LanguageData::default().with("probe", "alternate default"),
    ));
    let cases = include_str!("fixtures/yaml_configured_rows.jsonl").lines();
    assert_eq!(cases.clone().count(), 4);
    for row in cases {
        let case: Value = serde_json::from_str(row).unwrap();
        let steps = case["steps"].as_array().unwrap();
        let wrapped = case["wrapped"].as_bool().unwrap();
        let handle = configured((case["mode"] == "replace").then(|| alternate.clone()));
        assert!(handle.data_facet() == stock.data_facet());
        let types: Vec<_> = handle.node_types().collect();
        assert_eq!(
            json!(
                types
                    .iter()
                    .map(|row| properties(row, &alternate))
                    .collect::<Vec<_>>()
            ),
            case["types"]
        );
        let field =
            YamlFrontmatterLanguage::with_yaml(handle.clone()).state_field(Extension::default());
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            steps[0]["source"].as_str().unwrap(),
            Extension::group([
                if wrapped {
                    field.extension()
                } else {
                    handle.extension()
                },
                stock.data(LanguageData::default().with("probe", "stock")),
                slot.of(alternate.of(LanguageData::default().with("probe", "alternate"))),
            ]),
        )
        .unwrap();
        let wrapper = |state: &EditorState| state.context().field(&field).unwrap();
        let check = |state: &EditorState, step: &Value| {
            let source = step["source"].as_str().unwrap();
            assert_eq!(state.text().as_str(), source);
            let (attached, mounted) = (attached_language_snapshot(state), wrapper(state));
            let (doc, origin, front) = if wrapped {
                assert!(attached.is_none());
                let wrapper = mounted.as_ref().unwrap().as_ref().as_ref().unwrap();
                (
                    yaml(wrapper.body()),
                    wrapper.body_range().start,
                    wrapper.frontmatter().map(|front| front.yaml()),
                )
            } else {
                assert!(mounted.is_none());
                let raw = handle.parse(source).unwrap();
                let mut nodes = Vec::new();
                let mut pending = vec![raw.root()];
                while let Some(node) = pending.pop() {
                    let ty = node.node_type().unwrap();
                    assert!(std::ptr::eq(ty, types[usize::from(node.term())]));
                    let mut row = properties(ty, &alternate);
                    row.extend([json!(node.range().start), json!(node.range().end)]);
                    nodes.push(row);
                    pending.extend(node.children().rev());
                }
                assert_eq!(json!(nodes), step["raw"]);
                (yaml(attached.as_ref().unwrap().syntax()), 0, None)
            };
            assert_eq!(
                json!(attached_rows(doc, origin, &types, &alternate)),
                step["attached"]
            );
            assert_eq!(
                json!(front.map(|doc| attached_rows(doc, 0, &stock_types, &alternate))),
                step["front"]
            );
            let mut ranges = marks(doc, origin);
            if let Some(front) = front {
                ranges.extend(marks(front, 0));
            }
            ranges.sort_unstable();
            assert_eq!(json!(ranges), step["marks"]);
            let regions: Vec<_> = handle
                .find_regions(state)
                .into_iter()
                .map(|r| [r.start, r.end])
                .collect();
            assert_eq!(json!(regions), step["regions"]);
            for group in step["data"].as_array().unwrap() {
                for at in group[1].as_array().unwrap() {
                    let at = usize::try_from(at.as_u64().unwrap()).unwrap();
                    assert_eq!(
                        json!([
                            probe(state, at, Assoc::Before),
                            probe(state, at, Assoc::After)
                        ]),
                        group[0],
                        "{source:?} at {at}"
                    );
                }
            }
            for at in (1..source.len()).filter(|&at| {
                !source.is_char_boundary(at) || source.as_bytes()[at - 1..=at] == *b"\r\n"
            }) {
                for side in [Assoc::Before, Assoc::After] {
                    assert_eq!(probe(state, at, side), json!([false, [], []]));
                }
            }
        };
        check(&state, &steps[0]);
        let original = state.clone();
        for step in &steps[1..] {
            if step["withoutAlternate"] == true {
                let before = attached_language_snapshot(&state);
                let before_wrapper = wrapper(&state);
                state
                    .update(
                        Transaction::default()
                            .with_effects([slot.reconfigure(Extension::default())]),
                    )
                    .unwrap();
                if wrapped {
                    assert!(Arc::ptr_eq(
                        &before_wrapper.unwrap(),
                        &wrapper(&state).unwrap()
                    ));
                } else {
                    assert!(Arc::ptr_eq(
                        &before.unwrap(),
                        &attached_language_snapshot(&state).unwrap()
                    ));
                }
            } else {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(step["change"].clone()).unwrap();
                state
                    .update(Transaction::new(
                        ChangeSet::single(Change::new(from..to, insert)).unwrap(),
                    ))
                    .unwrap();
            }
            check(&state, step);
        }
        check(&original, &steps[0]);
    }
}

#[test]
fn configured_yaml_keeps_local_fallback_rowless_and_restores_rows_after_repair() {
    let handle = configured(None);
    let normal = "key: \"value\" # note";
    let mut state = EditorState::with_extensions(normal, handle.extension()).unwrap();
    for source in [
        format!("{}x{}", "[".repeat(160), "]".repeat(160)),
        format!("#{}", "x".repeat(1 << 20)),
    ] {
        let edit = |len, text: &str| {
            Transaction::new(ChangeSet::single(Change::new(0..len, text)).unwrap())
        };
        state.update(edit(normal.len(), &source)).unwrap();
        let fallback = attached_language_snapshot(&state).unwrap();
        let doc = yaml(fallback.syntax());
        assert!(doc.is_recovered());
        let mut pending = vec![doc.root()];
        while let Some(node) = pending.pop() {
            assert!(node.term().is_none());
            pending.extend(node.children());
        }
        // Keep the native stock metadata and marks, not configured directions.
        assert_eq!(probe(&state, 0, Assoc::After), json!([true, [], ["#"]]));
        assert!(marks(doc, 0).iter().all(|row| row.2 == "auto"));
        if source.len() > 1 << 20 {
            assert_eq!(marks(doc, 0), [(0, source.len(), "auto")]);
            assert!(matches!(
                handle.parse(&source),
                Err(ParseError::LimitExceeded { offset: 0 })
            ));
        }
        state.update(edit(source.len(), normal)).unwrap();
        let repaired = attached_language_snapshot(&state).unwrap();
        let doc = yaml(repaired.syntax());
        assert!(!doc.is_recovered());
        assert_eq!(probe(&state, 0, Assoc::After), json!([false, [], []]));
        assert_eq!(marks(doc, 0), [(0, 3, "auto"), (5, 12, "rtl")]);
    }
}
