use std::sync::{Arc, Mutex};

use codemirror_state::{
    Assoc, Precedence,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, FacetDependencies,
        LANGUAGE_DATA, LanguageData, LanguageDataProvider, StateField, TextInput,
        TransactionChanges, TransactionSpec, language_data_provider,
        language_data_provider_with_side,
    },
};
use serde_json::{Value, json};

const UNIT_KEY: &[u16] = &[0xd800];
type Calls = Arc<Mutex<Vec<Value>>>;

fn side_label(side: f64) -> String {
    if side == f64::INFINITY {
        "Infinity".into()
    } else if side == f64::NEG_INFINITY {
        "-Infinity".into()
    } else {
        side.to_string()
    }
}

fn named(name: impl Into<String>) -> Arc<LanguageData> {
    Arc::new(LanguageData::default().with("name", name.into()))
}

fn provider(id: &'static str, calls: &Calls) -> Extension {
    let calls = calls.clone();
    language_data_provider_with_side(move |state, at, side| {
        calls.lock().unwrap().push(json!([
            id,
            at,
            side_label(side),
            state.text().len(),
            state.selection().main().head()
        ]));
        let units: Vec<_> = id.encode_utf16().chain([0xdc00]).collect();
        let mut records = vec![
            named(id),
            Arc::new(LanguageData::default().with_units(UNIT_KEY, units)),
        ];
        if side == 0.0 {
            records.push(Arc::new(
                LanguageData::default()
                    .with("name", format!("{id}:neutral"))
                    .with_units(UNIT_KEY, vec![0xdfffu16]),
            ));
        }
        records.push(named(format!("{id}:last")));
        records
    })
}

fn assert_calls(calls: &Calls, row: &Value) {
    let actual = std::mem::take(&mut *calls.lock().unwrap());
    assert_eq!(
        json!(actual),
        row["calls"],
        "{}: provider calls",
        row["phase"]
    );
}

fn assert_queries(state: &EditorState, calls: &Calls, row: &Value) {
    for query in row["queries"].as_array().unwrap() {
        let at = usize::try_from(query["at"].as_u64().unwrap()).unwrap();
        let input = query["side"].as_str().unwrap();
        let side = if input == "default" {
            -1.0
        } else {
            input.parse().unwrap()
        };
        let names = state
            .language_data_at_with_side::<String>("name", at, side)
            .unwrap();
        let units = state
            .language_data_at_units_with_side::<Vec<u16>>(UNIT_KEY, at, side)
            .unwrap();
        assert_eq!(
            json!(names),
            query["names"],
            "{}: {at}, {input}",
            row["phase"]
        );
        assert_eq!(
            json!(units),
            query["unitValues"],
            "{}: {at}, {input}",
            row["phase"]
        );
    }
    assert_calls(calls, row);
}

#[test]
fn numeric_side_matches_pinned_custom_providers_across_snapshots() {
    let [initial, update, changed, retained]: [Value; 4] =
        include_str!("fixtures/utf16_language_data_side.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
    let calls = Calls::default();
    let slot = Compartment::new();
    let observer = StateField::new(
        |_| Ok(None::<[Vec<String>; 2]>),
        |_, tr| {
            Ok(Some([
                tr.start().language_data_at_with_side("name", 6, 0.0)?,
                tr.state().language_data_at_with_side("name", 6, -0.0)?,
            ]))
        },
    );
    let before = EditorState::new_with_extensions(
        TextInput::Units(&[97, 0xd83d, 0xde00, 0xd800, 122]),
        EditorSelection::single(2, 2),
        Extension::group([
            provider("fallback", &calls),
            (&observer).into(),
            slot.of(provider("initial", &calls).with_precedence(Precedence::High)),
        ]),
    )
    .unwrap();
    assert_queries(&before, &calls, &initial);
    let after = before
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: 5..5,
                insert: TextInput::Units(&[33]),
            }])),
            selection: Some(&EditorSelection::single(3, 3)),
            effects: &[
                slot.reconfigure(provider("changed", &calls).with_precedence(Precedence::High)),
                provider("appended", &calls)
                    .with_precedence(Precedence::Low)
                    .append(),
            ],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&before)
        .unwrap()
        .state;
    assert_eq!(
        json!(*after.field(&observer).unwrap().unwrap()),
        update["observed"]
    );
    assert_calls(&calls, &update);
    assert_queries(&after, &calls, &changed);
    assert_queries(&before, &calls, &retained);
}

#[test]
fn numeric_and_assoc_providers_share_one_ordered_list() {
    let exact = |id| -> Arc<LanguageDataProvider> {
        Arc::new(move |_, at, side| vec![named(format!("{id}:{at}:{}", side_label(side)))])
    };
    let first = exact("first");
    let computed = LANGUAGE_DATA.compute(FacetDependencies::document, move |_| {
        Ok(first.clone().into())
    });
    let legacy = language_data_provider(|_, at, side| vec![named(format!("{at}:{side:?}"))]);
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([computed, legacy, LANGUAGE_DATA.of(exact("last").into())]),
    )
    .unwrap();
    for at in [0, 1, usize::MAX] {
        for (side, expected) in [
            (0.0, "Before"),
            (-0.0, "Before"),
            (0.25, "After"),
            (f64::NAN, "Before"),
        ] {
            let records = state.language_data_objects_with_side(at, side).unwrap();
            let names: Vec<_> = records
                .iter()
                .map(|data| data.get::<String>("name").unwrap().as_str())
                .collect();
            let label = side_label(side);
            assert_eq!(
                names,
                [
                    format!("first:{at}:{label}"),
                    format!("{at}:{expected}"),
                    format!("last:{at}:{label}")
                ]
            );
        }
    }
    for (assoc, expected) in [
        (Assoc::Before, ["first:0:-1", "0:Before", "last:0:-1"]),
        (Assoc::After, ["first:0:1", "0:After", "last:0:1"]),
    ] {
        assert_eq!(
            state.language_data_at::<String>("name", 0, assoc).unwrap(),
            expected
        );
    }
}

#[test]
fn association_queries_skip_providers_past_document_end() {
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        language_data_provider_with_side(|_, _, _| panic!("checked query called a provider")),
    )
    .unwrap();
    for at in [2, usize::MAX] {
        assert!(
            state
                .language_data_objects(at, Assoc::Before)
                .unwrap()
                .is_empty()
        );
        assert!(
            state
                .language_data_at::<String>("name", at, Assoc::After)
                .unwrap()
                .is_empty()
        );
        assert!(
            state
                .language_data_at_units::<Vec<u16>>(UNIT_KEY, at, Assoc::After)
                .unwrap()
                .is_empty()
        );
    }
}
