//! Translations and dependent facet reads compared with @codemirror/state 6.7.6.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use codemirror_state::{
    Change, ChangeSet, Compartment, EditorState, Extension, Facet, PHRASES, PhraseMap, Transaction,
};
use serde_json::{Value, json};

#[test]
fn reconfiguration_keeps_the_same_ordered_phrase_maps() {
    replay("static");
}

#[test]
fn document_edits_keep_identical_computed_phrase_maps() {
    replay("single");
    replay("many");
}

fn replay(mode: &str) {
    let map = |word: &str| Arc::new(PhraseMap::from([("Open".into(), word.into())]));
    let primary = map("Ouvrir");
    let secondary = map("Öffnen");
    let twin = map("Ouvrir");
    let maps = |entries: &[Arc<PhraseMap>]| {
        Extension::group(entries.iter().cloned().map(|m| PHRASES.of(m)))
    };
    let reads = Arc::new(AtomicUsize::new(0));
    let computes = Arc::new(AtomicUsize::new(0));
    let observer = Facet::collect().compute_with_dependencies(|deps| deps.facet(&PHRASES), {
        let reads = reads.clone();
        move |state| {
            reads.fetch_add(1, Relaxed);
            Ok(state.facet(&PHRASES)?.len())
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
    let compartment = Compartment::new();
    let provider = match mode {
        "static" => compartment.of(maps(&[primary.clone(), secondary.clone()])),
        "single" => PHRASES.compute_with_dependencies(
            |deps| deps.document(),
            move |state| Ok(read_map(state.text().len())),
        ),
        "many" => PHRASES.compute_many_with_dependencies(|deps| deps.document(), {
            let secondary = secondary.clone();
            move |state| Ok(vec![read_map(state.text().len()), secondary.clone()])
        }),
        _ => unreachable!(),
    };
    let mut state =
        EditorState::with_extensions("x", Extension::group([observer, provider])).unwrap();
    let mut previous = None;
    for row in include_str!("fixtures/phrase_facet_identity.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["mode"] == mode)
    {
        let step = row["step"].as_str().unwrap();
        if step != "initial" {
            let transaction = if mode == "static" {
                let next = match step {
                    "same maps" => maps(&[primary.clone(), secondary.clone()]),
                    "reordered maps" => maps(&[secondary.clone(), primary.clone()]),
                    "equal contents" => maps(&[secondary.clone(), twin.clone()]),
                    "fewer maps" => maps(std::slice::from_ref(&secondary)),
                    "no maps" => maps(&[]),
                    _ => unreachable!(),
                };
                Transaction::default().with_effects([compartment.reconfigure(next)])
            } else {
                let end = state.text().len();
                Transaction::new(ChangeSet::single(Change::new(end..end, "x")).unwrap())
            };
            state.update(transaction).unwrap();
        }
        let maps = state.context().facet(&PHRASES).unwrap();
        let same = previous
            .replace(maps.clone())
            .map(|old| Arc::ptr_eq(&old, &maps));
        assert_eq!(
            json!({"mode": mode, "step": step, "computes": computes.load(Relaxed), "reads": reads.load(Relaxed),
                "same": same, "phrase": state.phrase("Open", &[]), "count": maps.len()}),
            row,
            "{mode}: {step}"
        );
    }
}
