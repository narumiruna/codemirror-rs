use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use codemirror_state::utf16::{
    ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Facet, FacetDependencies,
    PHRASES, PhraseMap, StateConfig, TextInput, TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn static_and_computed_phrase_identity_matches_pinned_state() {
    for mode in ["static", "single", "many"] {
        replay(mode);
    }
}

fn replay(mode: &str) {
    let key = units("Open");
    let map = |word: &str| Arc::new(PhraseMap::from([(key.clone(), units(word))]));
    let primary = map("Ouvrir");
    let secondary = map("Öffnen");
    let twin = map("Ouvrir");
    let maps = |entries: &[Arc<PhraseMap>]| {
        Extension::group(entries.iter().cloned().map(|m| PHRASES.of(m)))
    };
    let reads = Arc::new(AtomicUsize::new(0));
    let computes = Arc::new(AtomicUsize::new(0));
    let observer = Facet::collect().compute(FacetDependencies::phrases, {
        let reads = reads.clone();
        let key = key.clone();
        move |state| {
            reads.fetch_add(1, Relaxed);
            state.try_phrase(&key, &[])
        }
    });
    let read_map = {
        let (computes, primary, twin) = (computes.clone(), primary.clone(), twin.clone());
        move |length| {
            computes.fetch_add(1, Relaxed);
            if length < 3 {
                primary.clone()
            } else {
                twin.clone()
            }
        }
    };
    let slot = Compartment::new();
    let provider = match mode {
        "static" => slot.of(StateConfig::default()
            .with_phrases(primary.clone())
            .with_phrases(secondary.clone())),
        "single" => PHRASES.compute(FacetDependencies::document, move |state| {
            Ok(read_map(state.text().len()))
        }),
        "many" => PHRASES.compute_many(FacetDependencies::document, {
            let secondary = secondary.clone();
            move |state| Ok(vec![read_map(state.text().len()), secondary.clone()])
        }),
        _ => unreachable!(),
    };
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&units("x")),
        EditorSelection::single(0, 0),
        Extension::group([observer, provider]),
    )
    .unwrap();
    let mut previous = None;
    for row in include_str!("fixtures/phrase_facet_identity.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["mode"] == mode)
    {
        let step = row["step"].as_str().unwrap();
        if step != "initial" {
            state = if mode == "static" {
                let next = match step {
                    "same maps" => maps(&[primary.clone(), secondary.clone()]),
                    "reordered maps" => maps(&[secondary.clone(), primary.clone()]),
                    "equal contents" => maps(&[secondary.clone(), twin.clone()]),
                    "fewer maps" => maps(std::slice::from_ref(&secondary)),
                    "no maps" => maps(&[]),
                    _ => unreachable!(),
                };
                state.prepare_transaction(&[TransactionSpec {
                    effects: &[slot.reconfigure(next)],
                    ..Default::default()
                }])
            } else {
                let end = state.text().len();
                state.prepare_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: end..end,
                        insert: TextInput::Units(&[b'x' as u16]),
                    }])),
                    ..Default::default()
                }])
            }
            .unwrap()
            .apply()
            .unwrap()
            .state;
        }
        let maps = state.facet(&PHRASES).unwrap();
        let same = previous
            .replace(maps.clone())
            .map(|old| Arc::ptr_eq(&old, &maps));
        assert_eq!(
            json!({"mode": mode, "step": step, "computes": computes.load(Relaxed), "reads": reads.load(Relaxed),
                "same": same, "phrase": String::from_utf16(&state.phrase(&key, &[])).unwrap(), "count": maps.len()}),
            row,
            "{mode}: {step}"
        );
    }
}
