use std::sync::{Arc, Mutex};

use codemirror_state::utf16::{
    ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Facet, FacetDependencies,
    LANGUAGE_DATA, LanguageData, LanguageDataProvider, Precedence, StateEffectType, StateField,
    StateFieldOptions, Text, TextInput, TransactionChanges, TransactionSpec,
    language_data_provider_with_side,
};
use serde_json::{Value, json};

fn provider(id: &'static str) -> Arc<LanguageDataProvider> {
    Arc::new(move |state, at, side| {
        let len = state.text().len();
        let head = state.selection().main().head();
        let mut records = vec![
            Arc::new(
                LanguageData::default().with("name", format!("{id}:{len}:{head}:{at}:{side}")),
            ),
            Arc::new(LanguageData::default().with_units(&[0xd800], id.as_bytes()[0])),
        ];
        let word_chars = match id {
            "off" => Some(Vec::<u16>::new()),
            "on" | "legacy" => Some(vec![b'#' as u16]),
            _ => None,
        };
        if let Some(word_chars) = word_chars {
            records.push(Arc::new(
                LanguageData::default().with("wordChars", word_chars),
            ));
        }
        records
    })
}

#[test]
fn computed_language_data_matches_pinned_order_dependencies_and_cache() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let enable = StateEffectType::new();
    let enabled = StateField::define(
        |_| Ok(false),
        {
            let enable = enable.clone();
            move |value, update| {
                Ok(*value
                    || update
                        .transaction()
                        .effects
                        .iter()
                        .any(|e| e.get(&enable).is_some()))
            }
        },
        StateFieldOptions::default().compare(PartialEq::eq),
    );
    let from_field = LANGUAGE_DATA
        .from_field(enabled.reader(), {
            let calls = calls.clone();
            let (off, on) = (provider("off"), provider("on"));
            move |active| {
                calls.lock().unwrap().push("field");
                if *active {
                    on.clone().into()
                } else {
                    off.clone().into()
                }
            }
        })
        .with_precedence(Precedence::High);
    let single = LANGUAGE_DATA.compute(FacetDependencies::document, {
        let calls = calls.clone();
        let (early, late) = (provider("doc"), provider("doc"));
        move |state| {
            calls.lock().unwrap().push("doc");
            Ok(if state.text().len() < 7 {
                early.clone().into()
            } else {
                late.clone().into()
            })
        }
    });
    let many = LANGUAGE_DATA
        .compute_many(FacetDependencies::selection, {
            let calls = calls.clone();
            let both = [provider("first"), provider("last")];
            move |state| {
                calls.lock().unwrap().push("selection");
                Ok(if state.selection().main().head() == 2 {
                    both.clone().map(Into::into).to_vec()
                } else {
                    Vec::new()
                })
            }
        })
        .with_precedence(Precedence::Low);
    let fixed = provider("fixed");
    let content = || {
        Extension::group([
            from_field.clone(),
            single.clone(),
            LANGUAGE_DATA.of(fixed.clone().into()),
            many.clone(),
        ])
    };
    let observer = Facet::collect();
    let observe = observer.compute(|deps| deps.facet(&LANGUAGE_DATA), {
        let calls = calls.clone();
        move |state| {
            calls.lock().unwrap().push("observer");
            Ok(state.facet(&LANGUAGE_DATA)?.len())
        }
    });
    let slot = Compartment::new();
    let legacy = provider("legacy");
    let doc = Text::from_json(r#"["a😀\ud800#"]"#).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            (&enabled).into(),
            observe,
            language_data_provider_with_side(move |state, at, side| legacy(state, at, side)),
            slot.of(content()),
        ]),
    )
    .unwrap();
    let mut previous = None;
    for row in include_str!("fixtures/utf16_computed_language_data.jsonl").lines() {
        let expected: Value = serde_json::from_str(row).unwrap();
        let step = expected["step"].as_str().unwrap();
        let end = state.text().len();
        let append = [ChangeSpec {
            range: end..end,
            insert: TextInput::Units(&[b'x' as u16]),
        }];
        let (selection, edit, effects) = match step {
            "initial" | "no change" => (None, false, vec![]),
            "explicit same selection" => (Some(EditorSelection::single(0, 0)), false, vec![]),
            "move into pair" => (Some(EditorSelection::single(2, 2)), false, vec![]),
            "same callback" | "new callback" => (None, true, vec![]),
            "field update" => (None, false, vec![enable.of(())]),
            "same slot content" => (None, false, vec![slot.reconfigure(content())]),
            "remove" => (None, true, vec![slot.reconfigure(Extension::default())]),
            "reinstall with edit" => (None, true, vec![slot.reconfigure(content())]),
            _ => unreachable!(),
        };
        if step != "initial" {
            state = state
                .prepare_transaction(&[TransactionSpec {
                    changes: edit.then_some(TransactionChanges::Specs(&append)),
                    selection: selection.as_ref(),
                    effects: &effects,
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
        }
        let providers = state.facet(&LANGUAGE_DATA).unwrap();
        let same = previous
            .replace(providers.clone())
            .map(|old| Arc::ptr_eq(&old, &providers));
        let mut calls = std::mem::take(&mut *calls.lock().unwrap());
        calls.sort_unstable();
        assert_eq!(
            json!({"step": step, "calls": calls, "same": same, "count": state.facet(&observer).unwrap()[0],
                "names": state.language_data_at_with_side::<String>("name", 2, -0.0).unwrap(),
                "units": state.language_data_at_units_with_side::<u8>(&[0xd800], 2, -0.0).unwrap(),
                "word": state.word_range_at(4).map(|range| [range.start, range.end]),
            }),
            expected,
            "{step}"
        );
    }
}
