use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};

use codemirror_language::{StreamLanguage, StreamSettings, StreamViewport, StreamViewportOutput};
use codemirror_state::{Change, ChangeDesc, ChangeSet, EditorState, Extension, Text, Transaction};
use codemirror_stream_parser::{StreamParser, StringStream};
use codemirror_view::view::{
    EditorView, Viewport, ViewportConfig, ViewportJob, ViewportOutput, update_listener,
};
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

    fn blank_line(&self, state: &mut usize, _unit: usize) {
        self.push(json!(["blank", state]));
        *state += 1;
    }

    fn token(&self, stream: &mut StringStream<'_>, state: &mut usize) -> Option<Cow<'_, str>> {
        self.push(json!(["token", state, u32::from(stream.peek().unwrap())]));
        stream.skip_to_end();
        *state += 1;
        Some(
            if (*state).is_multiple_of(2) {
                "string"
            } else {
                "keyword"
            }
            .into(),
        )
    }
}

type Config = StreamViewport<Trace>;

fn snapshot(output: &StreamViewportOutput) -> Value {
    let end = output.parsed_to();
    let tokens = output
        .tokens(0..end)
        .unwrap()
        .map(|span| json!([span.range.start, span.range.end, span.tags[0].name()]))
        .collect::<Vec<_>>();
    json!({"end": end, "tokens": tokens})
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn unread_tail_input_replays_the_open_chunk_before_the_view_callback() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/stream_viewport_tail.jsonl")).unwrap();
    let source = row["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part[0].as_str().unwrap().repeat(byte(&part[1])))
        .collect::<String>();
    let at = byte(&row["at"]);
    let insert = row["insert"].as_str().unwrap();
    let edited = format!("{}{insert}", &source[..at]);
    let trace = Trace::default();
    let language = Arc::new(StreamLanguage::new(trace.clone()));
    let settings = StreamSettings::default();
    let config = Arc::new(Config::new(language.clone(), settings));
    let observed = Trace::default();
    let listener = update_listener({
        let observed = observed.clone();
        let trace = trace.clone();
        move |update| {
            if !update.input_steps.is_empty() {
                let output = StreamViewportOutput::published(update.state).unwrap();
                observed.push(json!([
                    update.input_steps.len(),
                    update.state.text().len(),
                    snapshot(output),
                    trace.take()
                ]));
            }
            Ok(())
        }
    });
    let state =
        EditorState::with_extensions(&source, Extension::group([config.extension(), listener]))
            .unwrap();
    let mut view = EditorView::<()>::new(state);
    let retained = view.state().clone();
    let initial = StreamViewportOutput::published(&retained).unwrap();
    assert_eq!(snapshot(initial), row["initial"]);
    assert!(!initial.complete());
    assert!(initial.parsed_to() < at);
    assert_eq!(json!(trace.take()), row["initialCalls"]);

    let visible = 0..initial.parsed_to();
    let viewport = Viewport::new(
        view.state().text(),
        visible.clone(),
        std::iter::once(visible),
    )
    .unwrap();
    view.set_viewport_geometry(viewport).unwrap();
    let old_work = view.viewport_idle_work::<Config>().unwrap();
    view.apply_headless_input(
        at..source.len(),
        insert,
        |state| {
            assert!(Arc::ptr_eq(
                initial,
                StreamViewportOutput::published(state).unwrap()
            ));
            Ok(Transaction::new(ChangeSet::single(Change::new(
                at..source.len(),
                insert,
            ))?))
        },
        (),
    )
    .unwrap();
    assert_eq!(view.state().text().as_str(), edited);
    let accepted = StreamViewportOutput::published(view.state()).unwrap();
    assert!(!Arc::ptr_eq(initial, accepted));
    assert_eq!(snapshot(accepted), row["accepted"]);
    assert_eq!(
        observed.take(),
        [json!([1, edited.len(), row["accepted"], row["editCalls"]])]
    );
    assert_eq!(
        view.run_viewport_idle::<Config>(&old_work, 1).unwrap(),
        None
    );

    assert!(view.force_viewport::<Config>(edited.len(), 10).unwrap());
    let complete = StreamViewportOutput::published(view.state()).unwrap();
    assert!(complete.complete());
    assert_eq!(snapshot(complete), row["complete"]);
    assert_eq!(json!(trace.take()), row["finishCalls"]);
    assert_eq!(snapshot(initial), row["initial"]);

    let standalone = language.parse(Text::new(&edited), settings).unwrap();
    assert!(
        complete
            .tokens(0..edited.len())
            .unwrap()
            .eq(standalone.tokens(0..edited.len()).unwrap())
    );
}

#[test]
fn deleting_the_unread_tail_can_finish_an_in_flight_prefix() {
    let line = format!("{}\r\n", "a".repeat(511));
    let source = line.repeat(9);
    let trace = Trace::default();
    let config = Arc::new(Config::new(
        Arc::new(StreamLanguage::new(trace.clone())),
        StreamSettings::default(),
    ));
    let state = EditorState::with_extensions(&source, config.extension()).unwrap();
    let mut view = EditorView::<()>::new(state);
    let initial = StreamViewportOutput::published(view.state())
        .unwrap()
        .clone();
    assert_eq!(initial.parsed_to(), 6 * line.len());
    assert!(
        view.ensure_viewport::<Config>(source.len(), 2)
            .unwrap()
            .is_none()
    );
    let end = view
        .viewport_worker::<Config>()
        .unwrap()
        .in_flight_progress()
        .unwrap();
    assert_eq!(end, 7 * line.len());
    trace.take();

    let changes = ChangeSet::single(Change::new(end..source.len(), "")).unwrap();
    view.update(Transaction::new(changes), (), |_| (None, ()))
        .unwrap();
    let complete = StreamViewportOutput::published(view.state()).unwrap();
    assert!(complete.complete());
    assert_eq!(complete.parsed_to(), end);
    assert_eq!(complete.tokens(0..end).unwrap().count(), 7);
    assert_eq!(
        trace.take(),
        [
            json!(["copy", 6]),
            json!(["token", 6, 97]),
            json!(["copy", 7])
        ]
    );
    assert!(!initial.complete());
}

#[test]
fn a_tail_description_does_not_hide_changed_bytes_or_breaks() {
    let config = Config::new(
        Arc::new(StreamLanguage::new(Trace::default())),
        StreamSettings::default(),
    );
    let cases = [
        // Same projected prefix, different original bytes.
        (Text::new("😀\rnext"), Text::new("😀\nTAIL"), true),
        // Same bytes through the frontier, but CR is now line content.
        (
            Text::new("😀\r\nnext"),
            Text::from_lines(&["😀\r", "TAIL"]),
            true,
        ),
        // An insertion exactly at the frontier joins the preceding CR.
        (Text::new("😀\rnext"), Text::new("😀\r\nnext"), false),
    ];
    for (old, new, replaces_tail) in cases {
        let end = old.len() - "next".len();
        let edit = if replaces_tail {
            end..old.len()
        } else {
            end..end
        };
        let inserted = new.len() + edit.len() - old.len();
        let desc = ChangeDesc::new(old.len(), vec![(edit, inserted)]).unwrap();
        let mut job = config.viewport_job(old);
        let (_, prefix) = job.advance(4, 1).unwrap();
        assert_eq!(prefix.unwrap().parsed_to(), end);
        assert!(!config.rebind_viewport_job(&mut job, &new, &desc));
    }
}
