use std::sync::{Arc, Mutex};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditError, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    Precedence, READ_ONLY, Transaction,
    view::{
        EditorView, TextDrop, TextDropPayload, TextDropTarget, clipboard_input_filter,
        clipboard_output_filter, drag_moves_selection,
        keymap::{KeyModifiers, KeyPlatform},
    },
};
use serde_json::{Value, json};

type Log = Arc<Mutex<Vec<Value>>>;

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn byte_at(state: &EditorState, position: &Value) -> usize {
    let pos = number(position);
    EditorSelection::from_utf16_json(
        &json!({"ranges": [{"anchor": pos, "head": pos}], "main": 0}),
        state.text(),
    )
    .unwrap()
    .main()
    .head()
}

fn filter(log: &Log, side: &'static str, tag: &'static str, empty: bool) -> Extension {
    let log = log.clone();
    let transform = move |text: String, state: &EditorState| {
        log.lock()
            .unwrap()
            .push(json!([side, tag, text, state.text().as_str()]));
        match (side, tag, empty) {
            ("out", "first", _) => format!("<{text}"),
            ("out", "second", _) => format!("{text}>"),
            ("in", "first", _) => format!("[{text}"),
            ("in", "second", true) => String::new(),
            ("in", "second", false) => format!("{text}]"),
            _ => unreachable!(),
        }
    };
    if side == "out" {
        clipboard_output_filter(transform)
    } else {
        clipboard_input_filter(transform)
    }
}

fn setup(spec: &Value, log: &Log) -> EditorView<()> {
    let mut extensions = vec![ALLOW_MULTIPLE_SELECTIONS.of(true)];
    if let Some(separator) = spec["separator"].as_str() {
        extensions.push(LINE_SEPARATOR.of(separator.to_owned()));
    }
    if spec["readOnly"] == true {
        extensions.push(READ_ONLY.of(true));
    }
    if let Some(kind) = spec["filters"].as_str() {
        for side in ["out", "in"] {
            extensions.push(filter(log, side, "second", kind == "empty"));
            extensions.push(filter(log, side, "first", false).with_precedence(Precedence::High));
        }
    }
    if let Some(policy) = spec["policy"].as_str() {
        let moves = policy == "move";
        let log = log.clone();
        extensions.push(drag_moves_selection(|_, _| panic!("lower policy ran")));
        extensions.push(
            drag_moves_selection(move |_, target| {
                log.lock()
                    .unwrap()
                    .push(json!(["policy", target.modifiers.control]));
                moves
            })
            .with_precedence(Precedence::High),
        );
    }
    let mut view = EditorView::new(
        EditorState::create(
            spec["doc"].as_str().unwrap(),
            None,
            Extension::group(extensions),
        )
        .unwrap(),
    );
    if let Some(ranges) = spec["ranges"].as_array() {
        let ranges: Vec<_> = ranges
            .iter()
            .map(|r| json!({"anchor": r[0], "head": r[1]}))
            .collect();
        let selection = EditorSelection::from_utf16_json(
            &json!({"ranges": ranges, "main": 0}),
            view.state().text(),
        )
        .unwrap();
        view.set_selection(selection).unwrap();
    }
    view
}

fn dispatch(view: &mut EditorView<()>, tr: Transaction) {
    view.update(tr, (), |_| (None, ())).unwrap();
}

fn replay(spec: &Value, log: &Log) -> (Option<String>, Vec<Value>) {
    let mut view = setup(spec, log);
    let exported = (spec["start"] == true).then(|| {
        let widget = spec["widget"]
            .as_array()
            .map(|r| byte_at(view.state(), &r[0])..byte_at(view.state(), &r[1]));
        view.start_text_drag(widget).unwrap()
    });
    for change in spec["edits"].as_array().into_iter().flatten() {
        let state = view.state();
        let range = byte_at(state, &change[0])..byte_at(state, &change[1]);
        let changes = state
            .changes([(range, change[2].as_str().unwrap())])
            .unwrap();
        dispatch(&mut view, Transaction::new(changes));
    }
    if !spec["select"].is_null() {
        let pos = byte_at(view.state(), &spec["select"]);
        view.set_selection(EditorSelection::single(pos, pos))
            .unwrap();
    }
    if spec["end"] == true {
        view.end_text_drag();
    }
    let mut output = Vec::new();
    let default = vec![json!({})];
    for drop in spec["drops"].as_array().unwrap_or(&default) {
        let position = drop["at"].as_u64().map_or(view.state().text().len(), |_| {
            byte_at(view.state(), &drop["at"])
        });
        let files;
        let payload = if let Some(raw_files) = drop["files"].as_array() {
            files = raw_files.iter().map(Value::as_str).collect::<Vec<_>>();
            TextDropPayload::Files(&files)
        } else if let Some(raw) = drop["text"].as_str() {
            TextDropPayload::ExternalText(raw)
        } else {
            TextDropPayload::LocalText(exported.as_deref().unwrap_or_default())
        };
        let target = TextDropTarget {
            position,
            platform: KeyPlatform::Linux,
            modifiers: KeyModifiers {
                control: drop["control"] == true,
                alt: drop["alt"] == true,
                ..KeyModifiers::default()
            },
        };
        let result = view.prepare_text_drop(target, payload).unwrap();
        let prevented = !matches!(result, TextDrop::Ignored);
        let transaction = if let TextDrop::Apply(transaction) = result {
            let before = view.state().text();
            let mut after = before.clone();
            transaction.changes().apply_to(&mut after).unwrap();
            let recorded = json!({
                "changes": transaction.changes().to_utf16_json(before).unwrap(),
                "selection": transaction.selection().unwrap().to_utf16_json(&after).unwrap(),
                "event": transaction.user_event(),
                "scroll": transaction.scroll_into_view(),
            });
            dispatch(&mut view, transaction);
            Some(recorded)
        } else {
            None
        };
        let state = view.state();
        output.push(json!({
            "prevented": prevented,
            "transaction": transaction,
            "doc": state.text().as_str(),
            "selection": state.selection().to_utf16_json(state.text()).unwrap(),
        }));
    }
    (exported, output)
}

#[test]
fn text_drops_match_pinned_chromium() {
    let mut count = 0;
    for line in include_str!("fixtures/view_text_drop.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let log = Log::default();
        let (exported, drops) = replay(&row["spec"], &log);
        let name = &row["name"];
        assert_eq!(json!(exported), row["exported"], "{name}: exported text");
        assert_eq!(
            json!(*log.lock().unwrap()),
            row["calls"],
            "{name}: callbacks"
        );
        assert_eq!(json!(drops), row["drops"], "{name}: drop results");
        count += 1;
    }
    assert_eq!(count, 24);
}

fn selected_view(doc: &str, from: usize, to: usize) -> EditorView<()> {
    EditorView::new(
        EditorState::create(
            doc,
            Some(EditorSelection::single(from, to)),
            Extension::default(),
        )
        .unwrap(),
    )
}

fn at(position: usize) -> TextDropTarget {
    TextDropTarget {
        position,
        platform: KeyPlatform::Linux,
        modifiers: KeyModifiers::default(),
    }
}

fn apply(result: TextDrop) -> Transaction {
    match result {
        TextDrop::Apply(tr) => tr,
        other => panic!("expected a text edit, got {other:?}"),
    }
}

#[test]
fn drag_source_tracks_accepted_undo_and_redo_and_clears_on_state_replacement() {
    let mut view = selected_view("ab CD ef", 3, 5);
    let payload = view.start_text_drag(None).unwrap();
    let changes = view.state().changes([(0..0, "😀")]).unwrap();
    dispatch(&mut view, Transaction::new(changes));
    assert_eq!(view.undo(), Some(()));
    assert_eq!(view.redo(), Some(()));
    view.take_scroll_request();
    let transaction = apply(
        view.prepare_text_drop(
            at(view.state().text().len()),
            TextDropPayload::LocalText(&payload),
        )
        .unwrap(),
    );
    dispatch(&mut view, transaction);
    assert_eq!(view.state().text().as_str(), "😀ab  efCD");
    assert_eq!(view.state().selection().main().range(), 10..12);
    assert!(view.take_scroll_request().is_none());

    assert_eq!(view.start_text_drag(None).unwrap(), "CD");
    view.set_state(selected_view("ab CD ef", 3, 5).state().clone());
    let transaction = apply(
        view.prepare_text_drop(at(8), TextDropPayload::LocalText(&payload))
            .unwrap(),
    );
    assert_eq!(transaction.user_event(), Some("input.drop"));
    dispatch(&mut view, transaction);
    assert_eq!(view.state().text().as_str(), "ab CD efCD");
}

#[test]
fn rejects_invalid_boundaries_and_does_not_delete_a_crossed_source() {
    let mut view = selected_view("😀ab CD ef", 7, 9);
    assert_eq!(
        view.start_text_drag(Some(1..2)),
        Err(EditError::InvalidRange)
    );
    let payload = view.start_text_drag(None).unwrap();
    assert!(matches!(
        view.prepare_text_drop(at(2), TextDropPayload::LocalText(&payload)),
        Err(EditError::InvalidRange)
    ));
    let changes = view.state().changes([(6..10, "X")]).unwrap();
    dispatch(&mut view, Transaction::new(changes));
    assert!(matches!(
        view.prepare_text_drop(
            at(view.state().text().len()),
            TextDropPayload::LocalText(&payload)
        ),
        Err(EditError::InvalidRange)
    ));
    assert_eq!(view.state().text().as_str(), "😀abXef");
    let target = TextDropTarget {
        platform: KeyPlatform::Mac,
        modifiers: KeyModifiers {
            alt: true,
            ..KeyModifiers::default()
        },
        ..at(view.state().text().len())
    };
    let transaction = apply(
        view.prepare_text_drop(target, TextDropPayload::LocalText(&payload))
            .unwrap(),
    );
    assert_eq!(transaction.user_event(), Some("input.drop"));
    dispatch(&mut view, transaction);
    assert_eq!(view.state().text().as_str(), "😀abXefCD");
}

#[test]
fn external_drop_does_not_move_a_stale_local_source_and_can_be_rejected_by_host() {
    let mut view = selected_view("ab CD ef", 3, 5);
    assert_eq!(view.start_text_drag(None).unwrap(), "CD");
    let transaction = apply(
        view.prepare_text_drop(at(8), TextDropPayload::ExternalText("foreign"))
            .unwrap(),
    );
    assert_eq!(transaction.user_event(), Some("input.drop"));
    assert_eq!(
        view.update_checked(
            transaction,
            (),
            |_| Err(EditError::InvalidRange),
            |_| unreachable!()
        ),
        Err(EditError::InvalidRange)
    );
    assert_eq!(view.state().text().as_str(), "ab CD ef");
    assert_eq!(view.undo_depth(), 0);
    let transaction = apply(
        view.prepare_text_drop(at(8), TextDropPayload::LocalText("CD"))
            .unwrap(),
    );
    assert_eq!(transaction.user_event(), Some("input.drop"));
    dispatch(&mut view, transaction);
    assert_eq!(view.state().text().as_str(), "ab CD efCD");
}
