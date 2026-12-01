use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use codemirror_language::{
    HighlightSpan, StreamLanguage, StreamSettings, StreamViewport, StreamViewportOutput,
};
use codemirror_state::{Change, ChangeSet, Compartment, EditorState, Extension, Text, Transaction};
use codemirror_stream_parser::{StreamParser, StringStream, TokenizeError};
use codemirror_view::view::{
    EditorView, ParseViewportError, Viewport, ViewportConfig, ViewportJob, ViewportOutput,
};
use serde_json::{Value, json};

#[derive(Default)]
struct LineCount(Arc<AtomicUsize>);

impl StreamParser for LineCount {
    type State = usize;

    fn start_state(&self, _unit: usize) -> usize {
        0
    }

    fn blank_line(&self, state: &mut usize, _unit: usize) {
        *state += 1;
    }

    fn token(&self, stream: &mut StringStream<'_>, state: &mut usize) -> Option<Cow<'_, str>> {
        if stream.peek() == Some('!') {
            return None;
        }
        self.0.fetch_add(1, Ordering::Relaxed);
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

type Config = StreamViewport<LineCount>;

fn fixture() -> (Value, String) {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/stream_viewport_prefix.jsonl")).unwrap();
    let source = row["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part[0].as_str().unwrap().repeat(byte(&part[1])))
        .collect::<String>();
    (row, source)
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn tokens<'a>(spans: impl Iterator<Item = HighlightSpan<'a>>) -> Vec<Value> {
    spans
        .map(|span| json!([span.range.start, span.range.end, span.tags[0].name()]))
        .collect()
}

fn snapshot(output: &StreamViewportOutput) -> Value {
    json!({"end": output.parsed_to(), "tokens": tokens(output.tokens(0..output.parsed_to()).unwrap())})
}

#[test]
fn one_round_crosses_the_512_unit_bound_at_a_complete_line() {
    let (row, source) = fixture();
    let config = Config::new(
        Arc::new(StreamLanguage::new(LineCount::default())),
        StreamSettings::default(),
    );
    let mut job = config.viewport_job(Text::new(source));
    assert_eq!(job.cutoff_after(0, 1), Some(4)); // round up inside the emoji
    let target = job.cutoff_after(0, 3000).unwrap();
    assert_eq!(target, byte(&row["bootstrapAt"]));
    let (rounds, output) = job.advance(target, 1).unwrap();
    assert_eq!(rounds, 1);
    assert!(output.is_none());
    assert_eq!(job.in_flight_progress(), Some(byte(&row["firstRound"])));
    let (rounds, output) = job.advance(target, 0).unwrap();
    assert_eq!(rounds, 0);
    assert!(output.is_none());
    let (_, output) = job.advance(target, 10).unwrap();
    assert_eq!(snapshot(&output.unwrap()), row["initial"]);
}

#[test]
fn view_stages_and_publishes_prefixes_using_open_checkpoint_replay() {
    let (row, source) = fixture();
    let calls = Arc::new(AtomicUsize::new(0));
    let language = Arc::new(StreamLanguage::new(LineCount(calls.clone())));
    let config = Arc::new(Config::new(language.clone(), StreamSettings::default()));
    let state = EditorState::with_extensions(&source, config.extension()).unwrap();
    assert!(StreamViewportOutput::published(&state).is_none());
    let mut view = EditorView::<()>::new(state);
    let retained = view.state().clone();
    let initial = StreamViewportOutput::published(&retained).unwrap();
    assert_eq!(snapshot(initial), row["initial"]);
    assert!(!initial.complete());
    assert!(initial.tokens(initial.parsed_to()..source.len()).is_none());
    assert!(initial.tokens(1..5).is_none());
    assert_eq!(
        tokens(initial.tokens(4..515).unwrap()),
        [json!([4, 512, "keyword"]), json!([514, 515, "string"])]
    );
    assert_eq!(initial.tokens(10..10).unwrap().count(), 0);

    let target = byte(&row["expandAt"]);
    let visible = std::iter::once(0..target);
    let viewport = Viewport::new(view.state().text(), 0..target, visible).unwrap();
    view.set_viewport_geometry(viewport).unwrap();
    let idle = view.viewport_idle_work::<Config>().unwrap();
    let step = view.run_viewport_idle::<Config>(&idle, 1).unwrap().unwrap();
    assert_eq!(
        (step.target, step.rounds, step.published),
        (target, 1, false)
    );
    assert!(
        view.viewport_worker::<Config>()
            .unwrap()
            .in_flight_progress()
            .unwrap()
            >= initial.parsed_to()
    );
    let stage = view.ensure_viewport::<Config>(target, 5).unwrap().unwrap();
    assert_eq!(snapshot(&stage), row["expanded"]);
    assert!(Arc::ptr_eq(
        initial,
        StreamViewportOutput::published(view.state()).unwrap()
    ));
    let revision = view.revision();
    assert!(view.force_viewport::<Config>(target, 0).unwrap());
    assert_eq!(view.revision(), revision);
    assert!(Arc::ptr_eq(
        &stage,
        StreamViewportOutput::published(view.state()).unwrap()
    ));

    assert!(view.force_viewport::<Config>(source.len(), 10).unwrap());
    let complete = StreamViewportOutput::published(view.state()).unwrap();
    assert!(complete.complete());
    assert_eq!(snapshot(complete), row["complete"]);
    let full_tokens = row["complete"]["tokens"].as_array().unwrap().len();
    let initial_tokens = row["initial"]["tokens"].as_array().unwrap().len();
    assert!((full_tokens..full_tokens + initial_tokens).contains(&calls.load(Ordering::Relaxed)));
    assert_eq!(snapshot(initial), row["initial"]);

    let full = language
        .parse(Text::new(&source), StreamSettings::default())
        .unwrap();
    assert!(
        complete
            .tokens(0..source.len())
            .unwrap()
            .eq(full.tokens(0..source.len()).unwrap())
    );
}

#[test]
fn error_keeps_old_publication_and_edits_or_detach_restart_the_worker() {
    let source = format!("{}\r\n!", "x".repeat(3100));
    let at = source.len() - 1;
    let language = Arc::new(StreamLanguage::new(LineCount::default()));
    let settings = StreamSettings::default();
    let error = TokenizeError::NoProgress { position: at };
    assert_eq!(
        language.parse(Text::new(&source), settings).err(),
        Some(error)
    );
    let config = Arc::new(Config::new(language, settings));
    let slot = Compartment::new();
    let state = EditorState::with_extensions(&source, slot.of(config.extension())).unwrap();
    let mut view = EditorView::<()>::new(state);
    let retained = view.state().clone();
    let initial = StreamViewportOutput::published(&retained).unwrap();
    assert_eq!(initial.parsed_to(), at);
    // This long line is the entire open fragment, with no reusable checkpoint.
    assert!(!view.force_viewport::<Config>(source.len(), 1).unwrap());
    assert_eq!(
        view.force_viewport::<Config>(source.len(), 1),
        Err(ParseViewportError::Parse(error))
    );
    assert!(Arc::ptr_eq(
        initial,
        StreamViewportOutput::published(view.state()).unwrap()
    ));

    let changes = ChangeSet::single(Change::new(at..at + 1, "😀")).unwrap();
    view.update(Transaction::new(changes), (), |_| (None, ()))
        .unwrap();
    assert!(view.force_viewport::<Config>(at + 4, 2).unwrap());
    let complete = StreamViewportOutput::published(view.state()).unwrap();
    assert_eq!(
        tokens(complete.tokens(at..at + 4).unwrap()),
        [json!([at, at + 4, "string"])]
    );
    assert_eq!(retained.text().as_str(), source);
    assert!(initial.tokens(at..at + 1).is_none());

    view.update(
        Transaction::default().with_effects([slot.reconfigure(Extension::default())]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(StreamViewportOutput::published(view.state()).is_none());
    assert!(view.viewport_worker::<Config>().is_none());
}
