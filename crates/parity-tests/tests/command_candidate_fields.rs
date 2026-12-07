//! Field reads on a valid stock key that proposes a missing main range.
use codemirror_rs::{
    ConfigurationError, EditError, TransactionCoordinates,
    commands::bindings::default_keymap,
    utf16::{
        CandidateFilterResult, ChangeSet, EditorSelection, EditorState, Extension, Facet,
        StateConfig, StateField, TextInput, TransactionPlan,
        command_keys::{CommandKeyDispatcher, CommandKeyError, CommandKeyResult},
        commands::history,
        history::{HISTORY_FIELD, INVERTED_EFFECTS, undo_depth},
        setup::{basic_setup, minimal_setup},
        view::{
            EditorView,
            keymap::{KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
        },
    },
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

fn main_index(p: &TransactionPlan) -> i64 {
    p.selection.as_ref().map_or_else(
        || {
            p.pending_selection
                .as_ref()
                .unwrap()
                .as_numeric()
                .main_index() as i64
        },
        |s| s.main_index() as i64,
    )
}

fn state(extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&"ab\ncd\nef\ngh\nij".encode_utf16().collect::<Vec<_>>()),
        EditorSelection::new(
            [1, 7, 14]
                .map(|p| EditorSelection::cursor(p, None, None, None))
                .to_vec(),
            2,
        )
        .unwrap(),
        extensions,
    )
    .unwrap()
}

fn down(view: &mut EditorView) -> Result<CommandKeyResult, CommandKeyError> {
    CommandKeyDispatcher::new(KeyPlatform::Linux).dispatch(
        view,
        "editor",
        KeyEvent::new(
            "ArrowDown",
            KeyModifiers {
                alt: true,
                ..Default::default()
            },
        ),
        Duration::ZERO,
        Default::default(),
    )
}

#[test]
fn ordinary_field_can_count_ranges_but_cannot_read_a_missing_main() {
    for line in
        include_str!("../../commands/tests/fixtures/projected_motion/candidate_fields.jsonl")
            .lines()
    {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["installed"] != true
            || row["read"] != true
            || row["replace"] != true
            || row["extra"] == "none"
        {
            continue;
        }
        let want_main = row["extra"] == "main";
        let field = StateField::new(
            |_| Ok(0),
            move |_, tr| {
                let selection = tr.state().selection();
                Ok(if want_main {
                    selection.main().head()
                } else {
                    selection.ranges().len()
                })
            },
        );
        let reader = field.reader();
        let config = StateConfig::new(&[], true).with_candidate_filter(move |tr| {
            let result = tr.result_context()?;
            assert_eq!(result.field(&HISTORY_FIELD)?.unwrap().undo_depth(), 1);
            assert_eq!(result.selection().as_numeric().main_index(), 2.0);
            assert_eq!(*result.field(&reader)?.unwrap(), 2);
            let mut plan = TransactionPlan::new(ChangeSet::of(tr.start().text().len(), [])?);
            plan.selection = Some(EditorSelection::single(1, 1));
            Ok(CandidateFilterResult::Replace(plan))
        });
        let start = state(Extension::group([
            history(Default::default()),
            (&field).into(),
            config.into(),
            keymap_input(default_keymap()),
        ]));
        let mut view = EditorView::new(start.clone());
        let key = down(&mut view);
        if want_main {
            assert_eq!(row["outcome"], "TypeError");
            assert!(matches!(
                key,
                Err(CommandKeyError::Command {
                    error: EditError::Configuration(ConfigurationError::InvalidFieldData),
                    ..
                })
            ));
            assert!(view.state().same_snapshot(&start));
        } else {
            assert_eq!(row["outcome"], true);
            assert!(key.unwrap().key.handled);
        }
        let saved: Value = serde_json::from_str(&view.state().to_json()).unwrap();
        assert_eq!(saved, row["after"]);
    }
}

#[test]
fn setup_presets_can_differ_when_a_filter_reads_the_proposed_fields() {
    for line in
        include_str!("../../commands/tests/fixtures/projected_motion/setup_candidate.jsonl").lines()
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let read = row["read"] == true;
        let trace = Arc::new(Mutex::new(vec![]));
        let inv = trace.clone();
        let filter = trace.clone();
        let start = state(Extension::group([
            if row["preset"] == "basic" {
                basic_setup()
            } else {
                minimal_setup()
            },
            INVERTED_EFFECTS.of(Arc::new(move |tr| {
                inv.lock()
                    .unwrap()
                    .push(json!(["invert", main_index(tr.transaction())]));
                Ok(vec![])
            })),
            StateConfig::new(&[], true)
                .with_candidate_filter(move |tr| {
                    filter
                        .lock()
                        .unwrap()
                        .push(json!(["filter", main_index(tr.plan())]));
                    if read {
                        let depth = tr
                            .result_context()?
                            .field(&HISTORY_FIELD)?
                            .unwrap()
                            .undo_depth();
                        filter.lock().unwrap().push(json!(["depth", depth]));
                    }
                    let mut p = TransactionPlan::new(ChangeSet::of(tr.start().text().len(), [])?);
                    p.selection = Some(EditorSelection::single(1, 1));
                    Ok(CandidateFilterResult::Specs(vec![(
                        TransactionCoordinates::Original,
                        p,
                    )]))
                })
                .into(),
            keymap_input(default_keymap()),
        ]));
        let mut view = EditorView::new(start.clone());
        let key = down(&mut view);
        assert_eq!(
            json!(*trace.lock().unwrap()),
            row["trace"],
            "{line}: {key:?}"
        );
        if row["outcome"] == true {
            assert!(key.unwrap().key.handled);
        } else {
            assert_eq!(row["outcome"], "TypeError");
            assert!(key.is_err());
            assert!(view.state().same_snapshot(&start));
        }
        let saved: Value = serde_json::from_str(&view.state().to_json()).unwrap();
        assert_eq!(saved, row["after"]);
    }
}

#[test]
fn result_reads_share_candidate_fields_without_installing_an_invalid_editor() {
    for line in
        include_str!("../../commands/tests/fixtures/projected_motion/candidate_fields.jsonl")
            .lines()
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let trace = Arc::new(Mutex::new(vec![]));
        let logged = trace.clone();
        let want_main = row["extra"] == "main";
        let field = StateField::define_candidate_shared(
            |_| Ok(Arc::new(-1)),
            move |_, tr| {
                let s = tr.state().selection().as_numeric();
                logged
                    .lock()
                    .unwrap()
                    .push(json!(["field", s.main_index() as i64]));
                Ok(Arc::new(if want_main {
                    s.main().ok_or(ConfigurationError::InvalidFieldData)?.head() as i64
                } else {
                    s.ranges().len() as i64
                }))
            },
            Default::default(),
        );
        let reader = field.reader();
        let counts = Facet::<i64, Vec<i64>>::collect();
        let count_reader = counts.reader();
        let logged = trace.clone();
        let ext = trace.clone();
        let inv = trace.clone();
        let read = row["read"] == true;
        let replace = row["replace"] == true;
        let hooks = StateConfig::new(&[], true)
            .with_candidate_filter(move |tr| {
                logged
                    .lock()
                    .unwrap()
                    .push(json!(["filter", main_index(tr.plan())]));
                if read {
                    let result = tr.result_context()?;
                    let depth = result.field(&HISTORY_FIELD)?.map_or(0, |h| h.undo_depth());
                    let observed = result.field(&reader)?.map(|v| *v);
                    logged.lock().unwrap().push(json!([
                        "result",
                        depth,
                        result.selection().as_numeric().main_index() as i64,
                        observed,
                        *result.facet(&count_reader)?
                    ]));
                }
                if !replace {
                    return Ok(CandidateFilterResult::Keep);
                }
                let mut plan = TransactionPlan::new(ChangeSet::of(tr.start().text().len(), [])?);
                plan.selection = Some(EditorSelection::single(1, 1));
                Ok(CandidateFilterResult::Specs(vec![(
                    TransactionCoordinates::Original,
                    plan,
                )]))
            })
            .with_optional_candidate_extender(move |tr| {
                ext.lock()
                    .unwrap()
                    .push(json!(["extend", main_index(tr.plan())]));
                Ok(None)
            });
        let state = state(Extension::group([
            if row["installed"] == true {
                history(Default::default())
            } else {
                Extension::default()
            },
            INVERTED_EFFECTS.of(Arc::new(move |tr| {
                inv.lock().unwrap().push(json!([
                    "invert",
                    main_index(tr.transaction()),
                    tr.state().selection().as_numeric().ranges().len()
                ]));
                Ok(vec![])
            })),
            if row["extra"] == "none" {
                Extension::default()
            } else {
                Extension::group([
                    (&field).into(),
                    counts.from_field(reader, |n| *n),
                    counts.compute_candidate_many(
                        |deps| deps.selection(),
                        |s| Ok(vec![s.selection().as_numeric().ranges().len() as i64]),
                    ),
                ])
            },
            hooks.into(),
            keymap_input(default_keymap()),
        ]));
        let mut view = EditorView::new(state.clone());
        let key = down(&mut view);
        assert_eq!(
            json!(*trace.lock().unwrap()),
            row["trace"],
            "{line}: {key:?}"
        );
        if row["outcome"] == true {
            assert!(key.unwrap().key.handled)
        } else {
            assert_eq!(row["outcome"], "TypeError");
            let want = if want_main {
                EditError::Configuration(ConfigurationError::InvalidFieldData)
            } else {
                EditError::InvalidSelection
            };
            assert!(
                matches!(key,Err(CommandKeyError::Command{error,..}) if error==want),
                "{line}: {key:?}"
            );
            assert!(view.state().same_snapshot(&state));
        }
        let saved: Value = serde_json::from_str(&view.state().to_json()).unwrap();
        assert_eq!(saved, row["after"], "{line}");
        assert_eq!(undo_depth(view.state()).unwrap(), row["depth"], "{line}");
    }
}
