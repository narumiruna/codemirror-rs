use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, Extension, Facet, FacetDependencies, PhraseMap,
    Precedence, StateConfig, Text, TextInput, TransactionSpec,
};
use serde_json::{Value, json};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn wire(units: &[u16]) -> String {
    let array = Text::from_lines(&[units]).unwrap().to_json();
    array[1..array.len() - 1].to_owned()
}

#[test]
fn configured_stock_values_and_translated_phrases_match_pinned_state() {
    let counts = Arc::new(Mutex::new(Vec::new()));
    let values = Facet::collect();
    let watch = |name,
                 dependency: fn(&mut FacetDependencies),
                 read: fn(&codemirror_state::utf16::StateContext<'_>) -> Value| {
        let counts = counts.clone();
        values.compute(dependency, move |state| {
            counts.lock().unwrap().push(name);
            Ok(read(state))
        })
    };
    let lenses = Extension::group([
        watch("separator", FacetDependencies::line_separator, |s| {
            json!(String::from_utf16(s.line_separator()).unwrap())
        }),
        watch("tab size", FacetDependencies::tab_size, |s| {
            json!(s.tab_size().unwrap())
        }),
        watch("read only", FacetDependencies::read_only, |s| {
            json!(s.read_only().unwrap())
        }),
        watch(
            "multiple selections",
            FacetDependencies::allow_multiple_selections,
            |s| json!(s.allow_multiple_selections()),
        ),
        watch("phrase maps", FacetDependencies::phrases, |s| {
            json!(wire(&s.phrase(&units("key"), &[&[0xdfff], &units("😺")])))
        }),
    ]);
    let mut broken = vec![0xd800];
    broken.extend(units("<$01|$2|$$|$0|$20|$999999999999999999999999>"));
    let entries = PhraseMap::from([(units("key"), broken), (units("blank"), vec![])]);
    let render = |entries| Extension::from(StateConfig::default().with_phrases(entries));
    let shared = Arc::new(entries.clone());
    let one = render(shared.clone());
    let also_one = render(shared);
    let two = render(Arc::new(PhraseMap::from([
        (units("key"), units("lower")),
        (units("other"), units("second")),
    ])));
    let duplicate = render(Arc::new(entries));
    let maps = Compartment::new();
    let policies = Compartment::new();
    let policy = |sep: &str, tab: usize, multi, read| {
        StateConfig::new(&units(sep), multi)
            .with_tab_size(NonZeroUsize::new(tab).unwrap())
            .with_read_only(read)
    };
    let original = Text::from_json(r#"["\ud800","e😺"]"#).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&original),
        EditorSelection::single(0, 0),
        Extension::group([
            lenses,
            maps.of(Extension::group([one.clone(), two.clone()])),
            policies.of(Extension::default()),
        ]),
    )
    .unwrap();
    let selection = EditorSelection::new(
        vec![
            EditorSelection::cursor(0, None, None, None),
            EditorSelection::cursor(3, None, None, None),
        ],
        1,
    )
    .unwrap();
    let cases = [
        (None, vec![]),
        (
            None,
            vec![policies.reconfigure(policy("", 4, false, false))],
        ),
        (
            None,
            vec![policies.reconfigure(policy("\n", 4, false, false))],
        ),
        (
            None,
            vec![maps.reconfigure(Extension::group([
                one.clone().with_precedence(Precedence::Low),
                one.clone().with_precedence(Precedence::High),
                two.clone(),
            ]))],
        ),
        (
            None,
            vec![maps.reconfigure(Extension::group([
                one.clone(),
                also_one.clone(),
                two.clone(),
            ]))],
        ),
        (
            None,
            vec![maps.reconfigure(Extension::group([also_one.clone(), one, two.clone()]))],
        ),
        (
            None,
            vec![maps.reconfigure(Extension::group([also_one, two.clone()]))],
        ),
        (
            None,
            vec![maps.reconfigure(Extension::group([duplicate.clone(), two.clone()]))],
        ),
        (
            None,
            vec![maps.reconfigure(Extension::group([two, duplicate]))],
        ),
        (
            Some(&selection),
            vec![policies.reconfigure(policy("\r\n", 8, true, true))],
        ),
        (Some(&selection), vec![]),
        (
            None,
            vec![
                maps.reconfigure(Extension::default()),
                policies.reconfigure(Extension::default()),
            ],
        ),
    ];
    let rows = include_str!("fixtures/utf16_stock_dependencies.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    assert_eq!(rows.clone().count(), cases.len());
    for (index, ((selection, effects), expected)) in cases.into_iter().zip(rows).enumerate() {
        if index != 0 {
            state = state
                .resolve_transaction(&[TransactionSpec {
                    selection,
                    effects: &effects,
                    ..TransactionSpec::default()
                }])
                .unwrap()
                .apply(&state)
                .unwrap()
                .state;
        }
        assert_eq!(
            json!({
                "name": expected["name"], "values": *state.facet(&values).unwrap(),
                "counts": std::mem::take(&mut *counts.lock().unwrap()),
                "blank": String::from_utf16(&state.phrase(&units("blank"), &[&units("x")])).unwrap(),
                "fallback": String::from_utf16(&state.phrase(&units("other"), &[])).unwrap(),
                "noArgs": wire(&state.phrase(&units("key"), &[])), "selection": state.selection().ranges().len(),
                "phraseMaps": state.config().phrase_maps().len(),
            }),
            expected
        );
    }
}
