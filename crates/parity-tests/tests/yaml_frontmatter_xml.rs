use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorState, Extension,
    Transaction,
    language::{
        IndentOptions, LanguageData,
        fold::foldable_in_state,
        get_indentation,
        lezer::{
            FOLD, INDENT, LANGUAGE_DATA, LanguageFacet, LrFoldCallback, LrIndentStrategy,
            ParseError,
        },
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{xml_language, yaml_language},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn wrapper(replaced: bool) -> YamlFrontmatterLanguage {
    let alternate = LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
    let fold: LrFoldCallback = Arc::new(|node, state| {
        let first = node.children().next()?.range();
        assert!(state.text().slice(first.clone())?.starts_with('<'));
        Some(first.end - 1..node.children().next_back()?.range().start + 1)
    });
    let indent: LrIndentStrategy = Arc::new(|context| {
        assert!(context.state().is_some());
        Some(27)
    });
    YamlFrontmatterLanguage::with_xml(
        xml_language()
            .with_node_props(&[
                FOLD.add(move |node| node.is("Element").then(|| Some(fold.clone()))),
                INDENT.add(move |node| node.is("Element").then(|| Some(indent.clone()))),
                LANGUAGE_DATA
                    .add(move |node| (node.is_top() && replaced).then(|| Some(alternate.clone()))),
            ])
            .configure(Some(true), None),
    )
}

fn inspect(state: &EditorState, wrapper: &YamlFrontmatterDocument, row: &Value) {
    let xml = xml_language();
    assert_eq!(state.text().as_str(), row["source"].as_str().unwrap());
    let body = wrapper.body_range();
    assert_eq!(json!([body.start, body.end]), row["body"]);
    let regions: Vec<_> = xml
        .find_regions(state)
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect();
    assert_eq!(json!(regions), row["regions"]);
    for probe in row["probes"].as_array().unwrap() {
        let at = byte(&probe[0]);
        for (side, expected) in [(Assoc::Before, &probe[1]), (Assoc::After, &probe[2])] {
            assert_eq!(
                json!([
                    xml.is_active_at(state, at, side),
                    state.language_data_at::<&str>("probe", at, side)
                ]),
                *expected,
                "{at} {side:?}"
            );
        }
    }
    for query in row["queries"].as_array().unwrap() {
        let at = byte(&query[0]);
        assert_eq!(
            json!(get_indentation(state, at, IndentOptions::default(), None).unwrap()),
            query[1],
            "indent {at}"
        );
        let fold = foldable_in_state(state, byte(&query[2]), byte(&query[3]))
            .map(|span| [span.start, span.end]);
        assert_eq!(json!(fold), query[4], "fold {at}");
    }
}

#[test]
fn configured_xml_body_keeps_parent_offsets_and_strict_updates_are_atomic() {
    let rows = include_str!("fixtures/yaml_frontmatter_xml.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let [initial, shift, reject, replace, retained] = rows.as_slice() else {
        unreachable!()
    };
    let field = wrapper(false)
        .state_field(xml_language().data(LanguageData::default().with("probe", "xml")));
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        initial["source"].as_str().unwrap(),
        Extension::group([
            slot.of(field.extension()),
            yaml_language().data(LanguageData::default().with("probe", "yaml")),
        ]),
    )
    .unwrap();
    let inspect_field = |state: &EditorState, row: &Value| {
        let snapshot = state.context().field(&field).unwrap().unwrap();
        inspect(state, snapshot.as_ref().as_ref().unwrap(), row);
    };
    inspect_field(&state, initial);
    let saved = state.clone();
    let update =
        |from, to, text| Transaction::new(ChangeSet::single(Change::new(from..to, text)).unwrap());
    state.update(update(5, 5, "新")).unwrap();
    inspect_field(&state, shift);
    let from = state.text().as_str().find("\"😀\"").unwrap();
    let error = state
        .update(update(from, from + '😀'.len_utf8() + 2, ""))
        .unwrap_err();
    assert!(
        matches!(error, EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset, .. })) if offset == byte(&reject["at"]))
    );
    inspect_field(&state, shift);
    let other = wrapper(true).state_field(Extension::default());
    state
        .update(Transaction::default().with_effects([slot.reconfigure(other.extension())]))
        .unwrap();
    inspect(
        &state,
        state
            .context()
            .field(&other)
            .unwrap()
            .unwrap()
            .as_ref()
            .as_ref()
            .unwrap(),
        replace,
    );
    inspect_field(&saved, retained);
}
