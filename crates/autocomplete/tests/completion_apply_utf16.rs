//! Replay actual Autocomplete 6.20.4 insertion and keyboard accept on State 6.7.6.

use std::{
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, PickedCompletion, apply_completion, insert_completion_text, picked_completion,
};
use codemirror_state::{
    Assoc, EditError, Transaction as ByteTransaction,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, EditorSelection, EditorState,
        PreparedTransaction, StateConfig, StateField, Text, TextInput, TransactionPlan,
    },
};

const EVENT: &str = "input.complete";
const REPLACE: &str = "test.replace";

#[test]
fn replay_pinned_string_application() {
    for row in include_str!("fixtures/completion_apply_utf16.tsv").lines() {
        let fields: Vec<_> = row.split('\t').collect();
        let [
            name,
            hooks,
            read_only,
            separator,
            doc,
            selection,
            source,
            insert,
            label,
            expected_trace,
            expected,
            expected_updates,
        ] = fields[..]
        else {
            panic!("invalid fixture row: {row}");
        };
        let doc = decode_doc(doc);
        let selection = decode_selection(selection);
        let source = decode_range(source);
        let insert = decode_units(insert);
        let label = decode_units(label);
        let trace = Arc::new(Mutex::new(Vec::new()));
        let updates = Arc::new(AtomicUsize::new(0));
        let mut config = StateConfig::new(&[], true).with_read_only(read_only == "1");
        if let Some(separator) = decode_units(separator) {
            config = config.with_line_separator(&separator);
        }
        if hooks != "-" {
            // Use the candidate's actual result and a result field, not its
            // starting state. In the keep case the cached result is reused.
            let field = StateField::new(|state| Ok(first(state.text())), {
                let updates = updates.clone();
                move |_, tr| {
                    let plan = tr.transaction();
                    if plan.is_user_event(EVENT) || plan.is_user_event(REPLACE) {
                        updates.fetch_add(1, Relaxed);
                    }
                    Ok(first(tr.state().text()))
                }
            });
            let reader = field.reader();
            config = config.with_field(&field).with_candidate_filter({
                let trace = trace.clone();
                move |tr| {
                    trace
                        .lock()
                        .unwrap()
                        .push(format!("transaction:{}", observe(tr)?));
                    if hooks == "replace" && *tr.state()?.field(&reader)?.unwrap() == Some(0xd800) {
                        let start = tr.start();
                        let changes = ChangeSet::of(
                            start.text().len(),
                            [Change::new(0..1, start.to_text(&[0x21])?)],
                        )?;
                        return Ok(CandidateFilterResult::Replace(TransactionPlan {
                            selection: Some(EditorSelection::single(1, 1)),
                            annotations: vec![
                                ByteTransaction::user_event_annotation().of(REPLACE.to_owned()),
                            ],
                            ..TransactionPlan::new(changes)
                        }));
                    }
                    Ok(CandidateFilterResult::Keep)
                }
            });
            if hooks == "protect" {
                config = config.with_candidate_change_filter({
                    let trace = trace.clone();
                    move |tr| {
                        trace
                            .lock()
                            .unwrap()
                            .push(format!("change:{}", observe(tr)?));
                        Ok(if *tr.state()?.field(&reader)?.unwrap() == Some(0xd800) {
                            ChangePermission::Protect(std::iter::once(0..1).collect())
                        } else {
                            ChangePermission::Allow
                        })
                    }
                });
            }
        }
        let start =
            EditorState::new_with_config(TextInput::Text(&doc), selection.clone(), config).unwrap();
        let result = if let Some(label) = &label {
            let option = Completion {
                insert: insert.as_deref(),
                detail: Some(&[0xd801]),
                ..Completion::new(label)
            };
            apply_completion(&start, source, &option)
        } else {
            insert_completion_text(&start, source, insert.as_deref().unwrap()).and_then(|plan| {
                assert!(trace.lock().unwrap().is_empty(), "{name}");
                assert_eq!(updates.load(Relaxed), 0, "{name}");
                assert!(plan.annotation(picked_completion()).is_none());
                start.prepare_transaction(&[plan.as_spec()]).map(Some)
            })
        };
        let actual = match result {
            Ok(Some(tr)) => {
                let observed = observe(&tr).unwrap();
                let cached = tr.state().unwrap().clone();
                let applied = tr.apply().unwrap();
                assert!(applied.state.same_snapshot(&cached), "{name}");
                assert_eq!(
                    applied.inverse.apply(applied.state.text()).unwrap(),
                    doc,
                    "{name}"
                );
                observed
            }
            Ok(None) => "blocked".to_owned(),
            Err(EditError::InvalidRange) => "invalid-range".to_owned(),
            Err(err) => panic!("{name}: {err:?}"),
        };
        assert_eq!(actual, expected, "{name}");
        let trace = trace.lock().unwrap();
        assert_eq!(
            if trace.is_empty() {
                "-".to_owned()
            } else {
                trace.join("#")
            },
            expected_trace,
            "{name}"
        );
        assert_eq!(
            updates.load(Relaxed).to_string(),
            expected_updates,
            "{name}"
        );
        assert_eq!(start.text(), &doc, "{name}");
        assert_eq!(start.selection(), &selection, "{name}");
    }
}

fn first(doc: &Text) -> Option<u16> {
    doc.iter_units(0..doc.len().min(1)).unwrap().next()
}

fn observe(tr: &PreparedTransaction<'_>) -> Result<String, EditError> {
    let plan = tr.plan();
    let state = tr.state()?;
    Ok([
        plan.changes.to_json(),
        state
            .text()
            .to_lines()
            .iter()
            .map(|line| encode_units(Some(line)))
            .collect::<Vec<_>>()
            .join(";"),
        encode_selection(state.selection()),
        encode_pick(plan.annotation(picked_completion())),
        if plan.is_user_event(EVENT) {
            EVENT
        } else if plan.is_user_event(REPLACE) {
            REPLACE
        } else {
            "-"
        }
        .to_owned(),
        u8::from(plan.scroll_into_view).to_string(),
    ]
    .join("|"))
}

fn encode_pick(picked: Option<&PickedCompletion>) -> String {
    match picked {
        None => "-".to_owned(),
        Some(item) => [
            Some(item.label.as_slice()),
            item.insert.as_deref(),
            item.detail.as_deref(),
        ]
        .into_iter()
        .map(encode_units)
        .collect::<Vec<_>>()
        .join("/"),
    }
}

fn encode_units(units: Option<&[u16]>) -> String {
    match units {
        None => "-".to_owned(),
        Some([]) => "~".to_owned(),
        Some(units) => units
            .iter()
            .map(|unit| format!("{unit:x}"))
            .collect::<Vec<_>>()
            .join(","),
    }
}

fn decode_units(units: &str) -> Option<Vec<u16>> {
    match units {
        "-" => None,
        "~" => Some(Vec::new()),
        _ => Some(
            units
                .split(',')
                .map(|unit| u16::from_str_radix(unit, 16).unwrap())
                .collect(),
        ),
    }
}

fn decode_doc(lines: &str) -> Text {
    let lines: Vec<_> = lines
        .split(';')
        .map(|line| decode_units(line).unwrap())
        .collect();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn decode_range(range: &str) -> Range<usize> {
    let (from, to) = range.split_once(',').unwrap();
    from.parse().unwrap()..to.parse().unwrap()
}

fn decode_selection(sel: &str) -> EditorSelection {
    let mut fields = sel.split(';');
    let main = fields.next().unwrap().parse().unwrap();
    let ranges = fields
        .map(|range| {
            let fields: Vec<_> = range.split(',').collect();
            let [anchor, head, assoc, bidi, goal] = fields[..] else {
                panic!("invalid range: {range}")
            };
            EditorSelection::range(
                anchor.parse().unwrap(),
                head.parse().unwrap(),
                goal.parse().ok(),
                bidi.parse().ok(),
                match assoc {
                    "1" => Some(Assoc::After),
                    "-1" => Some(Assoc::Before),
                    "0" => None,
                    _ => panic!("invalid assoc: {assoc}"),
                },
            )
        })
        .collect();
    EditorSelection::new(ranges, main).unwrap()
}

fn encode_selection(sel: &EditorSelection) -> String {
    fn optional(value: Option<impl ToString>) -> String {
        value.map_or_else(|| "-".to_owned(), |value| value.to_string())
    }
    let mut out = vec![sel.main_index().to_string()];
    out.extend(sel.ranges().iter().map(|range| {
        format!(
            "{},{},{},{},{}",
            range.anchor(),
            range.head(),
            match range.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            },
            optional(range.bidi_level()),
            optional(range.goal_column())
        )
    }));
    out.join(";")
}
