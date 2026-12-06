use std::{
    future::poll_fn,
    ops::Range,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    task::Poll,
};

use codemirror_rs::{
    Assoc, LanguageData, Transaction,
    language::{
        markdown::{
            MarkdownConfig, MarkdownUnitCodeChoice, MarkdownUnitCodeLoad, MarkdownUnitCodeParser,
            MarkdownUnitSyntax, markdown_data_facet_utf16, markdown_syntax_utf16,
            markdown_utf16_with_deferred_code_languages, prepare_markdown_code_refresh_utf16,
        },
        wast::{
            UNIT_SUBLANGUAGES, WastDataFacet, WastSublanguageMode, WastUnitSublanguage,
            wast_syntax_utf16,
        },
    },
    language_data::{LANGUAGES, LanguageDescription, UnavailableLanguage, wast_language},
    utf16::{Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput},
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

type Trace = Arc<Mutex<Vec<Value>>>;

struct Fixture {
    doc: Text,
    prefix: Text,
    rows: Vec<Value>,
}

impl Fixture {
    fn read() -> Self {
        let mut rows = include_str!("fixtures/markdown_deferred_wast.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap());
        let header = rows.next().unwrap();
        let pins: Value =
            serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
        for name in [
            "@codemirror/lang-markdown",
            "@codemirror/lang-wast",
            "@lezer/markdown",
        ] {
            let package = header["packages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|package| package["name"] == name)
                .unwrap();
            let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
                .into_iter()
                .flat_map(|table| pins[table].as_array().unwrap())
                .find(|pin| pin["name"] == name)
                .unwrap();
            for key in ["version", "integrity", "commit"] {
                assert_eq!(package[key], pin[key], "{name} {key}");
            }
        }
        let spec = rows.next().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(spec["lines"].clone()).unwrap();
        let prefix: Vec<u16> = serde_json::from_value(spec["prefix"].clone()).unwrap();
        Self {
            doc: Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap(),
            prefix: Text::from_units(&prefix).unwrap(),
            rows: rows.collect(),
        }
    }

    fn check(
        &self,
        step: &str,
        state: &EditorState,
        trace: &Trace,
        previous: Option<&MarkdownUnitSyntax>,
    ) {
        assert!(
            trace.lock().unwrap().is_empty(),
            "{step}: predicates must be lazy"
        );
        assert!(wast_syntax_utf16(state).unwrap().is_none());
        let expected = self.rows.iter().find(|row| row["step"] == step).unwrap();
        let syntax = syntax(state);
        let (host, included, root) = match (syntax.code_overlays(), syntax.pending_code_overlays())
        {
            ([code], []) => (
                json!(span(code.host_range())),
                json!(ranges(code.included_ranges())),
                code.root_in_source().name(),
            ),
            ([], [pending]) => (
                json!(span(pending.host_range())),
                json!(ranges(pending.included_ranges())),
                "",
            ),
            ([], []) => (Value::Null, Value::Null, ""),
            _ => panic!("{step}: expected at most one fence"),
        };
        assert_eq!(host, expected["host"], "{step} host");
        assert_eq!(included, expected["ranges"], "{step} ranges");
        assert_eq!(root, expected["root"], "{step} root");
        assert_eq!(
            json!(ranges(&wast_language().find_regions_utf16(state).unwrap())),
            expected["regions"],
            "{step} regions"
        );
        for [at, before, neutral, after] in
            serde_json::from_value::<Vec<[usize; 4]>>(expected["probes"].clone()).unwrap()
        {
            for (side, id) in [(-1.0, before), (0.0, neutral), (1.0, after)] {
                let data = match side {
                    -1.0 => state.language_data_at::<&str>("scope", at, Assoc::Before),
                    1.0 => state.language_data_at::<&str>("scope", at, Assoc::After),
                    _ => state.language_data_at_with_side::<&str>("scope", at, side),
                }
                .unwrap();
                let observed = std::mem::take(&mut *trace.lock().unwrap());
                assert_eq!(
                    json!([data, observed]),
                    expected["outcomes"][id],
                    "{step} at {at} side {side}"
                );
            }
        }
        if let Some(previous) = previous {
            assert_eq!(
                ptr::eq(
                    syntax.code_overlays()[0].tree(),
                    previous.code_overlays()[0].tree()
                ),
                expected["sameTree"].as_bool().unwrap(),
                "{step} mounted tree identity"
            );
        }
    }
}

fn scope(value: &'static str) -> LanguageData {
    LanguageData::default().with("scope", value)
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn ranges(ranges: &[Range<usize>]) -> Vec<[usize; 2]> {
    ranges.iter().cloned().map(span).collect()
}

fn syntax(state: &EditorState) -> Arc<MarkdownUnitSyntax> {
    markdown_syntax_utf16(state).unwrap().unwrap()
}

struct Scenario {
    state: EditorState,
    load: Arc<MarkdownUnitCodeLoad>,
    trace: Trace,
    release: Arc<AtomicBool>,
    attempts: Arc<AtomicUsize>,
    polls: Arc<AtomicUsize>,
}

impl Scenario {
    fn new(doc: &Text, fail_first: bool) -> Self {
        let trace: Trace = Arc::default();
        let rule = WastUnitSublanguage::new(
            WastSublanguageMode::Extend,
            WastDataFacet::new(Some(scope("sub"))),
            {
                let trace = trace.clone();
                move |node, state| {
                    let name = node.name();
                    let range = node.range();
                    let text = if matches!(name, "Keyword" | "String" | "BlockComment") {
                        state.text().slice_units(range.clone(), &[10]).unwrap()
                    } else {
                        Vec::new()
                    };
                    trace
                        .lock()
                        .unwrap()
                        .push(json!([name, range.start, range.end, text]));
                    matches!(name, "String" | "BlockComment")
                        || (name == "Keyword" && state.selection().main().head() == 0)
                }
            },
        );
        let wast = wast_language();
        let parser =
            MarkdownUnitCodeParser::Wast(wast.configure(Some(true), None).with_node_props(&[
                UNIT_SUBLANGUAGES.add(move |node| node.is_top().then(|| vec![rule.clone()])),
            ]));
        let release = Arc::new(AtomicBool::new(fail_first));
        let attempts = Arc::new(AtomicUsize::new(0));
        let polls = Arc::new(AtomicUsize::new(0));
        let description = LanguageDescription::match_name(LANGUAGES, "WebAssembly", false).unwrap();
        let load = Arc::new(MarkdownUnitCodeLoad::new(description, {
            let (attempts, polls, release) = (attempts.clone(), polls.clone(), release.clone());
            move |desc| {
                let index = attempts.fetch_add(1, Relaxed);
                let (polls, release, parser) = (polls.clone(), release.clone(), parser.clone());
                poll_fn(move |_| {
                    polls.fetch_add(1, Relaxed);
                    if !release.load(Relaxed) {
                        Poll::Pending
                    } else if index == 0 && fail_first {
                        Poll::Ready(Err(UnavailableLanguage {
                            name: desc.name,
                            source: desc.source,
                        }))
                    } else {
                        Poll::Ready(Ok(parser.clone()))
                    }
                })
            }
        }));
        let state = EditorState::new_with_extensions(
            TextInput::Text(doc),
            EditorSelection::single(0, 0),
            Extension::group([
                markdown_utf16_with_deferred_code_languages(
                    MarkdownConfig::default(),
                    Arc::new({
                        let load = load.clone();
                        move |word| {
                            word.iter()
                                .copied()
                                .eq("wast".encode_utf16())
                                .then(|| MarkdownUnitCodeChoice::Load(load.clone()))
                        }
                    }),
                    None,
                ),
                markdown_data_facet_utf16().of_utf16(scope("markdown")),
                wast.utf16_data(scope("wast")),
            ]),
        )
        .unwrap();
        Self {
            state,
            load,
            trace,
            release,
            attempts,
            polls,
        }
    }
}

fn change(state: &EditorState, range: Range<usize>, insert: &str) -> ChangeSet {
    ChangeSet::of(
        state.text().len(),
        [Change::new(
            range,
            state
                .to_text(&insert.encode_utf16().collect::<Vec<_>>())
                .unwrap(),
        )],
    )
    .unwrap()
}

fn body_number(state: &EditorState) -> Range<usize> {
    let needle: Vec<_> = "const 0".encode_utf16().collect();
    let start = state
        .text()
        .to_units()
        .windows(needle.len())
        .position(|text| text == needle)
        .unwrap();
    start + needle.len() - 1..start + needle.len()
}

#[test]
fn deferred_wast_publication_and_edit_identity_match_the_pin() {
    let fixture = Fixture::read();
    let scenario = Scenario::new(&fixture.doc, false);
    let retained = &scenario.state;
    let trace = &scenario.trace;
    fixture.check("pending", retained, trace, None);
    let changes = ChangeSet::of(
        retained.text().len(),
        [Change::new(0..0, fixture.prefix.clone())],
    )
    .unwrap();
    let candidate = retained
        .prepare_transaction(&[codemirror_rs::utf16::TransactionSpec {
            changes: Some(codemirror_rs::utf16::TransactionChanges::Prepared(&changes)),
            ..Default::default()
        }])
        .unwrap();
    assert!(
        prepare_markdown_code_refresh_utf16(retained)
            .unwrap()
            .is_none()
    );
    fixture.check("pending edit", candidate.state().unwrap(), trace, None);
    let edited_pending = candidate.apply().unwrap().state;
    assert_eq!(scenario.attempts.load(Relaxed), 1);
    assert_eq!(scenario.polls.load(Relaxed), 0);
    scenario.release.store(true, Relaxed);
    scenario
        .load
        .pending_load()
        .unwrap()
        .now_or_never()
        .unwrap()
        .unwrap();
    assert_eq!(scenario.polls.load(Relaxed), 1);
    fixture.check("pending edit", &edited_pending, trace, None);

    let refresh = prepare_markdown_code_refresh_utf16(&edited_pending)
        .unwrap()
        .unwrap();
    assert!(refresh.plan().changes.is_empty());
    assert_eq!(
        refresh
            .plan()
            .annotation(Transaction::add_to_history_annotation()),
        Some(&false)
    );
    let preview = syntax(refresh.state().unwrap());
    fixture.check("ready", refresh.state().unwrap(), trace, None);
    fixture.check("pending edit", &edited_pending, trace, None);
    let state = refresh.apply().unwrap().state;
    assert!(Arc::ptr_eq(&preview, &syntax(&state)));
    let ready = syntax(&state);
    let state = state
        .update(
            &ChangeSet::of(state.text().len(), []).unwrap(),
            Some(EditorSelection::single(1, 1)),
        )
        .unwrap()
        .state;
    fixture.check("selection only", &state, trace, Some(&ready));
    fixture.check("retained pending", retained, trace, None);
    assert_eq!(scenario.attempts.load(Relaxed), 1);
    assert_eq!(scenario.polls.load(Relaxed), 1);

    let near = ready.code_overlays()[0].host_range().end + 2;
    let near = state
        .update(&change(&state, near..near, "!"), None)
        .unwrap()
        .state;
    fixture.check("short prefix", &near, trace, Some(&ready));

    let at = state.text().len() - 1;
    let state = state
        .update(&change(&state, at..at, "!"), None)
        .unwrap()
        .state;
    fixture.check("edited tail", &state, trace, Some(&ready));
    let tail = syntax(&state);
    let state = state
        .update(&change(&state, 2..2, "!"), None)
        .unwrap()
        .state;
    fixture.check("shifted", &state, trace, Some(&tail));
    let shifted = syntax(&state);
    let body = body_number(&state);
    let state = state
        .update(&change(&state, body, "1"), None)
        .unwrap()
        .state;
    fixture.check("edited body", &state, trace, Some(&shifted));
}

#[test]
fn deferred_wast_retries_without_publishing_to_a_replaced_document() {
    let fixture = Fixture::read();
    let scenario = Scenario::new(&fixture.doc, true);
    let initial = &scenario.state;
    let trace = &scenario.trace;
    let failed = scenario.load.pending_load().unwrap();
    assert!(scenario.load.load().now_or_never().unwrap().is_err());
    assert!(scenario.load.pending_load().is_none());
    assert!(
        prepare_markdown_code_refresh_utf16(initial)
            .unwrap()
            .is_none()
    );
    fixture.check("failed", initial, trace, None);
    assert_eq!(scenario.attempts.load(Relaxed), 1);

    scenario.release.store(false, Relaxed);
    let retried = initial
        .update(&change(initial, body_number(initial), "2"), None)
        .unwrap()
        .state;
    fixture.check("retry pending", &retried, trace, None);
    assert_eq!(scenario.attempts.load(Relaxed), 2);
    assert_eq!(scenario.polls.load(Relaxed), 1);
    let removed = retried
        .update(&change(&retried, 0..retried.text().len(), "prose"), None)
        .unwrap()
        .state;
    scenario.release.store(true, Relaxed);
    scenario
        .load
        .pending_load()
        .unwrap()
        .now_or_never()
        .unwrap()
        .unwrap();
    assert!(failed.now_or_never().unwrap().is_err());
    assert!(
        prepare_markdown_code_refresh_utf16(&removed)
            .unwrap()
            .is_none()
    );
    let refresh = prepare_markdown_code_refresh_utf16(&retried)
        .unwrap()
        .unwrap();
    let mut stale = refresh.plan().clone();
    stale.changes = ChangeSet::of(removed.text().len(), []).unwrap();
    let stale = stale.apply(&removed).unwrap().state;
    assert!(Arc::ptr_eq(&syntax(&removed), &syntax(&stale)));
    fixture.check("removed before ready", &stale, trace, None);
    fixture.check("retry ready", &refresh.apply().unwrap().state, trace, None);
    assert_eq!(scenario.attempts.load(Relaxed), 2);
    assert_eq!(scenario.polls.load(Relaxed), 2);
}
