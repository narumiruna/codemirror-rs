use std::sync::{Arc, Mutex};

use codemirror_collab::utf16::{
    CollabConfig, EffectMapping, SharedEffectType, Update, collab, prepare_pinned_updates,
};
use codemirror_state::{
    AnnotationType,
    utf16::{
        ChangePermission, ChangeSet, EditorSelection, EditorState, Extension, RangeEdit,
        SelectionRange, StateConfig, StateEffect, Text, TextInput, TransactionChanges,
        TransactionExtension, TransactionSpec,
    },
};

#[derive(Default)]
struct Trace(Arc<Mutex<Vec<String>>>);

impl Trace {
    fn effect_type(&self) -> SharedEffectType<&'static str> {
        let calls = self.0.clone();
        SharedEffectType::with_mapping_result(move |label, mapping| {
            let map = match mapping {
                EffectMapping::Full(changes) => changes.to_json(),
                EffectMapping::Description(_) => "desc".into(),
            };
            let desc = mapping.desc();
            calls.lock().unwrap().push(format!(
                "{label}:{}->{}:{map}",
                desc.length(),
                desc.new_length()
            ));
            codemirror_state::utf16::EffectMap::Keep
        })
    }

    fn check(&self, name: &str, doc: &Text, effects: &[StateEffect], originals: &[StateEffect]) {
        let (_, expected) = include_str!("fixtures/collab_utf16_full_effect_mapping.tsv")
            .lines()
            .filter_map(|row| row.split_once('\t'))
            .find(|(case, _)| *case == name)
            .expect("case in the pinned fixture");
        let actual = format!("{}\t{}", doc.to_json(), self.0.lock().unwrap().join(";"));
        assert_eq!(actual, expected, "{name}");
        assert_eq!(effects.len(), originals.len());
        assert!(effects.iter().zip(originals).all(|(a, b)| a.same_value(b)));
    }
}

fn editor(extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&[u16::from(b'a')]),
        EditorSelection::single(0, 0),
        extensions,
    )
    .unwrap()
}

#[test]
fn peer_effect_gets_full_identity_from_annotation_only_extender() {
    let trace = Trace::default();
    let calls = trace.0.clone();
    let note = AnnotationType::<bool>::new();
    let extender = StateConfig::default().with_transaction_extender({
        let note = note.clone();
        move |_, _| {
            calls.lock().unwrap().push("extender".into());
            TransactionExtension {
                annotations: vec![note.of(true)],
                ..Default::default()
            }
        }
    });
    let state = editor(Extension::group([
        collab(CollabConfig::new("local", 0)),
        extender.into(),
    ]));
    let original = [trace.effect_type().of("first")];
    let b = ChangeSet::from_json(r#"[1,[0,"b"]]"#).unwrap();
    let update = Update::new("peer", b).with_effects(original.clone());
    let receipt = prepare_pinned_updates(&state, 0, &[update])
        .unwrap()
        .apply()
        .unwrap();
    assert_eq!(receipt.annotation(&note), Some(&true));
    trace.check(
        "receive-extender",
        receipt.state.text(),
        &receipt.effects,
        &original,
    );
}

#[test]
fn sequential_effect_gets_the_actual_later_insertion() {
    let trace = Trace::default();
    let originals = [trace.effect_type().of("first")];
    let state = editor(Extension::group([]));
    let b = ChangeSet::from_json(r#"[1,[0,"b"]]"#).unwrap();
    let result = state
        .prepare_transaction(&[
            TransactionSpec {
                effects: &originals,
                ..Default::default()
            },
            TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&b)),
                sequential: true,
                ..Default::default()
            },
        ])
        .unwrap()
        .apply()
        .unwrap();
    trace.check(
        "sequential",
        result.state.text(),
        &result.effects,
        &originals,
    );
}

#[test]
fn simultaneous_specs_keep_text_in_both_maps() {
    let trace = Trace::default();
    let mark = trace.effect_type();
    let originals = [mark.of("first"), mark.of("second")];
    let state = editor(Extension::group([]));
    let x = ChangeSet::from_json(r#"[[0,"x"],1]"#).unwrap();
    let b = ChangeSet::from_json(r#"[1,[0,"b"]]"#).unwrap();
    let result = state
        .prepare_transaction(&[(&x, &originals[..1]), (&b, &originals[1..])].map(
            |(changes, effects)| TransactionSpec {
                changes: Some(TransactionChanges::Prepared(changes)),
                effects,
                ..Default::default()
            },
        ))
        .unwrap()
        .apply()
        .unwrap();
    trace.check(
        "simultaneous",
        result.state.text(),
        &result.effects,
        &originals,
    );
}

#[test]
fn rejected_changes_use_only_the_inverse_description() {
    let trace = Trace::default();
    let originals = [trace.effect_type().of("first")];
    let state = editor(
        StateConfig::default()
            .with_change_filter(|_, _| ChangePermission::Reject)
            .into(),
    );
    let b = ChangeSet::from_json(r#"[1,[0,"b"]]"#).unwrap();
    let result = state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&b)),
            effects: &originals,
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap();
    trace.check("filtered", result.state.text(), &result.effects, &originals);
}

#[test]
fn range_edits_keep_text_in_both_maps() {
    let trace = Trace::default();
    let mark = trace.effect_type();
    let originals = [mark.of("first"), mark.of("second")];
    let state = EditorState::new_with_config(
        TextInput::Units(&[u16::from(b'a')]),
        EditorSelection::new(
            vec![SelectionRange::new(0, 0), SelectionRange::new(1, 1)],
            0,
        )
        .unwrap(),
        StateConfig::new(&[10], true),
    )
    .unwrap();
    let edits =
        [r#"[[0,"x"],1]"#, r#"[1,[0,"b"]]"#].map(|wire| ChangeSet::from_json(wire).unwrap());
    let result = state
        .change_by_range(|range| {
            Ok(RangeEdit {
                changes: edits[range.from()].clone(),
                selection: range,
                effects: vec![originals[range.from()].clone()],
            })
        })
        .unwrap();
    let doc = result.changes.apply(state.text()).unwrap();
    trace.check("range-edit", &doc, &result.effects, &originals);
}
