use std::sync::{Arc, Mutex};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, AnnotationType, Assoc, Change, ChangePermission, ChangeSet,
    EditError, EditorSelection, EditorState, Extension, LINE_SEPARATOR, MapMode, StateEffectType,
    StateField, Transaction,
    TransactionCoordinates::{self, Original, Sequential},
    TransactionExtension, TransactionFilterResult, change_filter, transaction_extender,
    transaction_filter, transaction_spec_filter,
};
use serde_json::{Value, json};

type Point = (&'static str, usize);
type Spec = (TransactionCoordinates, Transaction);

#[derive(Clone)]
struct Trace {
    calls: Arc<Mutex<Vec<Value>>>,
    point: StateEffectType<Point>,
    tag: AnnotationType<&'static str>,
}

impl Trace {
    fn new() -> Self {
        Self {
            calls: Arc::default(),
            point: StateEffectType::with_mapping(|&(label, at): &Point, changes| {
                changes
                    .map_pos(at, Assoc::After, MapMode::TrackDel)
                    .map(|mapped| (label, mapped))
            }),
            tag: AnnotationType::new(),
        }
    }

    fn points<'a>(&'a self, tx: &'a Transaction) -> impl Iterator<Item = Point> + 'a {
        tx.effects()
            .iter()
            .filter_map(|e| e.get(&self.point).copied())
    }

    fn tags(&self, tx: &Transaction) -> Vec<&'static str> {
        tx.annotation_values(&self.tag).copied().collect()
    }

    fn record(&self, stage: &str, tx: &Transaction) {
        self.calls.lock().unwrap().push(json!([
            stage,
            tx.user_event(),
            !tx.changes().is_empty(),
            tx.scroll_into_view(),
            self.tags(tx),
            self.points(tx).map(|(label, _)| label).collect::<Vec<_>>()
        ]));
    }

    fn mixed(&self, state: &EditorState, bypass: bool) -> Result<Vec<Spec>, EditError> {
        let first = Transaction::new(state.changes([(6..6, "X::猫")])?)
            .with_selection(EditorSelection::single(11, 11))
            .with_effects([self.point.of(("first", 11))])
            .with_annotation(self.tag.of("one"))
            .with_user_event("input.type");
        let second = replace(7, 9, "Q")
            .with_selection(EditorSelection::new(
                vec![
                    EditorSelection::cursor(5, Some(Assoc::After), None, None),
                    EditorSelection::range(9, 6, None, None, None),
                ],
                1,
            )?)
            .with_effects([self.point.of(("original", 8))])
            .with_annotation(self.tag.of("two"))
            .with_user_event("later");
        let third = replace(12, 14, "🦊")
            .with_effects([self.point.of(("sequential", 16))])
            .with_scroll_into_view();
        let third = if bypass {
            third.without_filtering()
        } else {
            third
        };
        Ok(vec![
            (Sequential, first),
            (Original, second),
            (Sequential, third),
        ])
    }

    fn proposal(&self) -> Transaction {
        replace(6, 8, "YY")
            .with_selection(EditorSelection::single(7, 7))
            .with_effects([self.point.of(("proposal", 7))])
            .with_user_event("proposal")
    }

    fn extender(&self, label: &'static str, scroll: bool) -> Extension {
        let trace = self.clone();
        transaction_extender(move |state, tx| {
            trace.record(label, tx);
            let length = tx.changes().desc(state.text().len()).unwrap().new_length();
            TransactionExtension {
                effects: vec![trace.point.of((label, length))],
                annotations: vec![trace.tag.of(label)],
                scroll_into_view: scroll,
            }
        })
    }
}

fn replace(from: usize, to: usize, insert: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap())
}

fn selection(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            (range.anchor(), range.head(), assoc)
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

#[test]
fn transaction_spec_batches_and_filter_replacements_match_the_pin() {
    let mut rows = include_str!("fixtures/state_transaction_specs.jsonl").lines();
    assert_eq!(
        serde_json::from_str::<Value>(rows.next().unwrap()).unwrap()["pin"]["version"],
        "6.7.6"
    );
    for row in rows {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let rewrite = matches!(name, "replacement" | "cleared");
        let clear = name == "cleared";
        let trace = Trace::new();
        let change = change_filter({
            let trace = trace.clone();
            move |_, tx| {
                trace.record("change", tx);
                if rewrite {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                }
            }
        });
        let outer = if clear {
            let trace = trace.clone();
            transaction_spec_filter(move |_, tx| {
                trace.record("outer", &tx);
                Ok(TransactionFilterResult::Specs(vec![]))
            })
        } else {
            let trace = trace.clone();
            transaction_filter(move |_, tx| {
                trace.record("outer", &tx);
                Ok(tx)
            })
        };
        let inner = transaction_spec_filter({
            let trace = trace.clone();
            move |state, tx| {
                trace.record("inner", &tx);
                Ok(if rewrite {
                    TransactionFilterResult::Specs(trace.mixed(state, !clear)?)
                } else {
                    TransactionFilterResult::Transaction(tx)
                })
            }
        });
        let field = StateField::new(|_| Ok(0), {
            let trace = trace.clone();
            move |old, update| {
                trace.record("field", update.transaction());
                Ok(old + 1)
            }
        });
        let mut state = EditorState::create(
            "a😀::bcdef",
            Some(EditorSelection::single(5, 5)),
            Extension::group([
                LINE_SEPARATOR.of("::".into()),
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                change,
                outer,
                inner,
                trace.extender("left", false),
                trace.extender("right", true),
                field.extension(),
            ]),
        )
        .unwrap();
        let specs = match name {
            "mixed" | "later-bypass" => trace.mixed(&state, name == "later-bypass").unwrap(),
            "replacement" | "cleared" => vec![(Original, trace.proposal())],
            "first-bypass" => vec![(Original, trace.proposal().without_filtering())],
            "empty" => vec![],
            _ => panic!("unknown fixture: {name}"),
        };
        let tx = state.resolve_transaction_specs(specs).unwrap();
        assert_eq!(state.text().as_str(), "a😀\nbcdef");
        assert_eq!(state.selection().main().head(), 5);
        assert_eq!(*state.context().field(&field).unwrap().unwrap(), 0);
        let resolved_calls = trace.calls.lock().unwrap().len();
        let changes: Vec<_> = tx
            .changes()
            .changes()
            .map(|(r, insert)| json!([r.start, r.end, insert]))
            .collect();
        let explicit = tx.selection().map(selection);
        let effects = trace.points(&tx).collect::<Vec<_>>();
        let tag = tx.annotation(&trace.tag).copied();
        let tags = trace.tags(&tx);
        state.apply_resolved(tx).unwrap();
        assert_eq!(
            json!({
                "name": name, "doc": state.text().as_str(), "changes": changes,
                "display": state.slice_doc(0..state.text().len()),
                "explicit": explicit, "selection": selection(state.selection()),
                "effects": effects, "tag": tag, "tags": tags,
                "resolved_calls": resolved_calls, "calls": *trace.calls.lock().unwrap(),
                "field": *state.context().field(&field).unwrap().unwrap(),
            }),
            row,
            "{name}"
        );
    }
}

#[test]
fn invalid_local_specs_do_not_reach_filters_or_change_state() {
    let state =
        EditorState::with_extensions("😀z", change_filter(|_, _| panic!("invalid batch"))).unwrap();
    let invalid = state.resolve_transaction_specs([
        (Original, replace(0, 4, "猫")),
        (Sequential, replace(1, 2, "")), // Inside 猫, even though the next spec would erase it.
        (Sequential, replace(0, 2, "")),
    ]);
    assert!(matches!(invalid, Err(EditError::InvalidRange)));
    let invalid = state.resolve_transaction_specs([
        (
            Original,
            replace(4, 5, "").with_selection(EditorSelection::single(1, 1)),
        ),
        (
            Original,
            Transaction::default().with_selection(EditorSelection::single(0, 0)),
        ),
    ]);
    assert!(matches!(invalid, Err(EditError::InvalidSelection)));
    let bound = ChangeSet::from_json(&json!([5]), state.text()).unwrap();
    let invalid = state.resolve_transaction_specs([
        (Original, replace(0, 4, "")),
        (Sequential, Transaction::new(bound)),
    ]);
    assert!(matches!(invalid, Err(EditError::MismatchedLength)));
    assert_eq!(state.text().as_str(), "😀z");
}

#[test]
fn invalid_filter_replacements_stop_before_extenders_and_do_not_apply() {
    let mut state = EditorState::with_extensions(
        "😀z",
        Extension::group([
            transaction_filter(|_, _| panic!("invalid replacement reached next filter")),
            transaction_spec_filter(|_, _| {
                Ok(TransactionFilterResult::Specs(vec![(
                    Original,
                    replace(1, 4, "x"),
                )]))
            }),
            transaction_extender(|_, _| panic!("invalid replacement reached extenders")),
        ]),
    )
    .unwrap();
    assert_eq!(
        state.update(replace(4, 5, "Q")),
        Err(EditError::InvalidRange)
    );
    assert_eq!(state.text().as_str(), "😀z");
    assert_eq!(state.selection(), &EditorSelection::single(0, 0));
}

#[test]
fn prebuilt_specs_keep_raw_crlf_and_native_byte_coordinates() {
    let mut state =
        EditorState::with_extensions("a😀\r\nz", LINE_SEPARATOR.of("::".into())).unwrap();
    let tx = state
        .resolve_transaction_specs([
            (Original, replace(7, 7, "猫\r\n")),
            (
                Sequential,
                replace(12, 13, "Q").with_selection(EditorSelection::single(12, 12)),
            ),
        ])
        .unwrap();
    let snapshot = state.clone();
    let applied = state.apply_resolved(tx).unwrap().unwrap();
    assert_eq!(state.text().as_str(), "a😀\r\n猫\r\nQ");
    assert_eq!(state.selection().main().head(), 12);
    assert_eq!(state.text().line_count(), 3);
    assert_eq!(state.slice_doc(0..13).unwrap(), "a😀::猫::Q");
    let mut restored = state.text().clone();
    applied.inverse.apply_to(&mut restored).unwrap();
    assert_eq!(&restored, snapshot.text());
    assert_eq!(restored.as_str(), "a😀\r\nz");
}
