use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};

use codemirror_language::{
    IndentOptions, StreamLanguage, StreamSettings, StreamViewport, StreamViewportOutput,
};
use codemirror_state::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
};
use codemirror_stream_parser::{StreamParser, StringStream};
use codemirror_view::view::{EditorView, Viewport, ViewportOutput};
use serde_json::{Value, json};

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Vec<Value>>>);

impl Trace {
    fn push(&self, call: Value) {
        self.0.lock().unwrap().push(call);
    }

    fn take(&self) -> Vec<Value> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl StreamParser for Trace {
    type State = usize;

    fn start_state(&self, unit: usize) -> usize {
        self.push(json!(["start", unit]));
        0
    }

    fn copy_state(&self, state: &usize) -> usize {
        self.push(json!(["copy", state]));
        *state
    }

    fn blank_line(&self, state: &mut usize, _: usize) {
        self.push(json!(["blank", state]));
        *state += 10;
    }

    fn token(&self, stream: &mut StringStream<'_>, state: &mut usize) -> Option<Cow<'_, str>> {
        let indent = stream.indentation();
        self.push(json!([
            "token",
            state,
            stream.peek().map(u32::from),
            indent
        ]));
        *state += indent + 1;
        stream.skip_to_end();
        Some("keyword".into())
    }
}

type Config = StreamViewport<Trace>;

fn byte(value: &Value) -> Option<usize> {
    value.as_u64().map(|byte| usize::try_from(byte).unwrap())
}

fn probe(state: &EditorState, trace: &Trace, expected: &Value, name: &Value) {
    let lookup = |from| {
        (Some(from) == byte(&expected["override"][0]))
            .then(|| byte(&expected["override"][1]).unwrap())
    };
    let options = IndentOptions {
        override_indentation: expected["override"].is_array().then_some(&lookup),
        simulate_break: byte(&expected["breakAt"]),
        simulate_double_break: expected["double"].as_bool().unwrap(),
    };
    let column =
        StreamViewportOutput::indentation(state, byte(&expected["at"]).unwrap(), options).unwrap();
    let label = &expected["label"];
    assert_eq!(json!(column), expected["column"], "{name}: {label}");
    assert_eq!(json!(trace.take()), expected["calls"], "{name}: {label}");
}

#[test]
fn indentation_reads_published_checkpoints_and_replays_using_stored_lines() {
    let rows = include_str!("fixtures/stream_viewport_indentation.jsonl");
    assert_eq!(rows.lines().count(), 2);
    for row in rows.lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = &row["name"];
        let input = row["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| part[0].as_str().unwrap().repeat(byte(&part[1]).unwrap()))
            .collect::<String>();
        let trace = Trace::default();
        let language = StreamLanguage::new(trace.clone()).with_indent(|trace, state, after, cx| {
            let pos = cx.position();
            let indent = cx.line_indent(pos, Assoc::After).unwrap();
            trace.push(json!([
                "indent",
                state,
                after.chars().next().map(u32::from),
                indent,
                cx.column(pos, Assoc::After).unwrap(),
                cx.text_after_pos_utf16(pos, Assoc::After).unwrap().count()
            ]));
            Some(state + indent)
        });
        let config = Arc::new(Config::new(Arc::new(language), StreamSettings::default()));
        let slot = Compartment::new();
        let extension = slot.of(config.extension());
        let state = if let Some(separator) = row["separator"].as_str() {
            EditorState::create(
                input,
                None,
                Extension::group([extension, LINE_SEPARATOR.of(separator.into())]),
            )
            .unwrap()
        } else {
            EditorState::with_extensions(input, extension).unwrap()
        };
        assert_eq!(
            StreamViewportOutput::indentation(&state, 0, IndentOptions::default()),
            Ok(None)
        );
        assert!(trace.take().is_empty());

        let mut view = EditorView::<()>::new(state);
        let retained = view.state().clone();
        let initial = StreamViewportOutput::published(&retained).unwrap();
        let first = &row["initial"];
        assert_eq!(initial.parsed_to(), byte(&first["end"]).unwrap(), "{name}");
        trace.take();
        for expected in first["probes"].as_array().unwrap() {
            probe(view.state(), &trace, expected, name);
        }
        if row["separator"].is_null() {
            let split = retained.text().as_str().find("\r\n").unwrap() + 1;
            assert_eq!(
                StreamViewportOutput::indentation(&retained, split, IndentOptions::default()),
                Ok(None)
            );
            assert!(trace.take().is_empty());
        }

        let split = retained.text().as_str().find('😀').unwrap() + 1;
        assert_eq!(
            StreamViewportOutput::indentation(&retained, split, IndentOptions::default()),
            Ok(None)
        );
        assert!(trace.take().is_empty());

        let visible = 0..initial.parsed_to();
        view.set_viewport_geometry(
            Viewport::new(
                view.state().text(),
                visible.clone(),
                std::iter::once(visible),
            )
            .unwrap(),
        )
        .unwrap();
        let edit = &row["edit"];
        let range = byte(&edit[0]).unwrap()..byte(&edit[1]).unwrap();
        let insert = edit[2].as_str().unwrap();
        let changes = ChangeSet::single(Change::new(range.clone(), insert)).unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        assert_eq!(
            view.state()
                .text()
                .slice(range.start..view.state().text().len()),
            Some(insert)
        );
        assert_eq!(retained.text().slice(range), Some("    tail😀"));
        let accepted = StreamViewportOutput::published(view.state()).unwrap();
        assert!(!Arc::ptr_eq(initial, accepted));
        let edited = &row["edited"];
        assert_eq!(
            accepted.parsed_to(),
            byte(&edited["end"]).unwrap(),
            "{name}"
        );
        trace.take();
        for expected in edited["probes"].as_array().unwrap() {
            probe(view.state(), &trace, expected, name);
        }

        let len = view.state().text().len();
        let stage = view.ensure_viewport::<Config>(len, 20).unwrap().unwrap();
        assert!(stage.complete());
        trace.take();
        assert_eq!(
            StreamViewportOutput::indentation(view.state(), len, IndentOptions::default()),
            Ok(None)
        );
        assert!(
            trace.take().is_empty(),
            "query did not read the staged parse"
        );
        assert!(view.force_viewport::<Config>(len, 0).unwrap());
        assert!(
            trace.take().is_empty(),
            "publication did not run the parser"
        );
        let current = StreamViewportOutput::published(view.state()).unwrap();
        assert!(Arc::ptr_eq(current, &stage));
        let complete = &row["complete"];
        assert_eq!(
            current.parsed_to(),
            byte(&complete["end"]).unwrap(),
            "{name}"
        );
        for expected in complete["probes"].as_array().unwrap() {
            probe(view.state(), &trace, expected, name);
        }

        view.update(
            Transaction::default().with_effects([slot.reconfigure(Extension::default())]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        assert_eq!(
            StreamViewportOutput::indentation(view.state(), 0, IndentOptions::default()),
            Ok(None)
        );
        assert!(trace.take().is_empty());
        for expected in first["probes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["override"].is_null())
        {
            probe(&retained, &trace, expected, name);
        }
    }
}
