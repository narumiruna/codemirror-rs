use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        CandidateFilterResult, ChangeSet, Compartment, EditorSelection, EditorState, Extension,
        StateConfig, StateEffectType, StateField, StateFieldOptions, Text, TextInput,
        TransactionChanges, TransactionExtension, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

#[test]
fn reconfigured_resolves_the_same_candidate_as_the_pinned_getter() {
    for line in include_str!("fixtures/utf16_reconfigured.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let slot = Compartment::new();
        let inactive = Compartment::new();
        let custom = StateEffectType::new();
        let original = Extension::default();
        let updates = Arc::new(AtomicUsize::new(0));
        let accepted = Arc::new(AtomicUsize::new(0));
        let field = StateField::define(
            |_| Ok(()),
            {
                let updates = updates.clone();
                move |_, _| {
                    updates.fetch_add(1, Relaxed);
                    Ok(())
                }
            },
            StateFieldOptions::default().after_update({
                let accepted = accepted.clone();
                move |_, _, _, _| {
                    accepted.fetch_add(1, Relaxed);
                    Ok(())
                }
            }),
        );
        let mut config = StateConfig::default().with_field(&field);
        if name == "filtered-effect" {
            config = config.with_candidate_filter(|_| Ok(CandidateFilterResult::Specs(vec![])));
        }
        if name == "extender-effect" {
            config = config.with_candidate_extender(|_| {
                Ok(TransactionExtension {
                    effects: vec![Extension::default().append()],
                    ..TransactionExtension::default()
                })
            });
        }
        let extensions = Extension::group([slot.of(original.clone()), config.into()]);
        let text = Text::from_json(r#"["\ud800x","y"]"#).unwrap();
        let start = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            extensions.clone(),
        )
        .unwrap();
        let changes = ChangeSet::from_json(r#"[1,[1,"z"],2]"#).unwrap();
        let effect = match name {
            "nonconfig-effect" => Some(custom.of(())),
            "same-slot" => Some(slot.reconfigure(original)),
            "inactive-slot" => Some(inactive.reconfigure(Extension::default())),
            "replace-same-root" | "replace-and-edit" => Some(extensions.reconfigure()),
            "append-empty" => Some(Extension::default().append()),
            "filtered-effect" => Some(slot.reconfigure(Extension::default())),
            _ => None,
        };
        let prepared = start
            .prepare_transaction(&[TransactionSpec {
                changes: matches!(name, "edit" | "replace-and-edit")
                    .then_some(TransactionChanges::Prepared(&changes)),
                effects: effect.as_slice(),
                user_event: (name == "annotation-only").then_some("select"),
                ..TransactionSpec::default()
            }])
            .unwrap();
        let before = updates.load(Relaxed);
        let expected = row["reconfigured"].as_bool().unwrap();
        assert_eq!(prepared.reconfigured().unwrap(), expected, "{name}");
        let after = updates.load(Relaxed);
        assert_eq!(prepared.reconfigured().unwrap(), expected, "{name}");
        assert_eq!(
            json!([before, after, updates.load(Relaxed)]),
            row["updates"],
            "{name}"
        );
        assert_eq!(accepted.load(Relaxed), 0, "{name}");
        let staged = prepared.state().unwrap().clone();
        let result = prepared.apply().unwrap();
        assert!(staged.same_snapshot(&result.state), "{name}");
        assert_eq!(accepted.load(Relaxed), 1, "{name}");
        assert_eq!(result.reconfigured(), expected, "{name}");
        assert_eq!(json!(result.doc_changed()), row["docChanged"], "{name}");
        assert_eq!(
            json!(slot.get(&result.state).is_some()),
            row["slotPresent"],
            "{name}"
        );
        assert_eq!(
            json!(inactive.get(&result.state).is_some()),
            row["inactivePresent"],
            "{name}"
        );
    }
}

#[test]
fn an_invalid_result_cannot_report_a_successful_reconfiguration() {
    let start = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let compartment = Compartment::new();
    let conflicting = [
        compartment.of(Extension::default()),
        compartment.of(Extension::default()),
    ];
    let effects = [Extension::group(conflicting).append()];
    let prepared = start
        .prepare_transaction(&[TransactionSpec {
            effects: &effects,
            ..TransactionSpec::default()
        }])
        .unwrap();
    let Err(error @ EditError::Configuration(_)) = prepared.reconfigured() else {
        panic!("the duplicated compartment must fail");
    };
    assert_eq!(prepared.apply().unwrap_err(), error);
    assert!(
        !TransactionPlan::new(ChangeSet::of(0, []).unwrap())
            .apply(&start)
            .unwrap()
            .reconfigured()
    );
    assert!(matches!(
        error,
        EditError::Configuration(ConfigurationError::DuplicateCompartment)
    ));
}
