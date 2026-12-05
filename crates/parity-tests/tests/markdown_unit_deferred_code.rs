use std::{
    ops::Range,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use codemirror_rs::{
    Assoc, LanguageData, Transaction,
    language::{
        css::css_language,
        javascript::{JavascriptOptions, javascript_language},
        lezer::NodeProp,
        markdown::{
            MarkdownConfig, MarkdownUnitCodeChoice, MarkdownUnitCodeLoad, MarkdownUnitCodeParser,
            markdown_code_catalog_loads_utf16, markdown_data_facet_utf16, markdown_syntax_utf16,
            markdown_utf16_with_deferred_code_languages, prepare_markdown_code_refresh_utf16,
        },
    },
    language_data::{LANGUAGES, LanguageDescription, UnavailableLanguage, json_language},
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionFilterResult,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn ranges(input: impl IntoIterator<Item = Range<usize>>) -> Vec<[usize; 2]> {
    input.into_iter().map(span).collect()
}

fn description(name: &str) -> &'static LanguageDescription {
    LanguageDescription::match_name(LANGUAGES, name, false).unwrap()
}

fn replay_load(
    name: &str,
    parser: MarkdownUnitCodeParser,
    counters: Arc<[AtomicUsize; 3]>,
    index: usize,
) -> Arc<MarkdownUnitCodeLoad> {
    Arc::new(MarkdownUnitCodeLoad::new(description(name), move |_| {
        counters[index].fetch_add(1, Ordering::Relaxed);
        std::future::ready(Ok(parser.clone()))
    }))
}

fn marked_data(value: char) -> LanguageData {
    LanguageData::default().with("role", value)
}

fn fixture_text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn snapshot(state: &EditorState, marker: &NodeProp<&'static str>, expected: &Value) {
    let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
    let code: Vec<_> = syntax.code_overlays().iter().map(|code| json!({
        "host": span(code.host_range()), "ranges": ranges(code.included_ranges().iter().cloned()),
        "marker": code.root_in_source().prop(marker),
    })).collect();
    let pending: Vec<_> = syntax.pending_code_overlays().iter().filter(|pending| !pending.included_ranges().is_empty()).map(|pending| json!({
        "host": span(pending.host_range()), "ranges": ranges(pending.included_ranges().iter().cloned()),
    })).collect();
    let len = state.text().len();
    let mut data = String::new();
    for at in 0..=len {
        for side in [Assoc::Before, Assoc::After] {
            let roles = state.language_data_at::<char>("role", at, side).unwrap();
            data.push(roles.first().copied().unwrap_or('-'));
        }
    }
    let js = javascript_language(JavascriptOptions::default());
    assert_eq!(
        json!({"name": expected["name"], "code": code, "pending": pending, "data": data,
        "regions": [ranges(std::iter::once(0..len)), ranges(css_language().find_regions_utf16(state).unwrap()),
                    ranges(js.find_regions_utf16(state).unwrap()), ranges(json_language().find_regions_utf16(state).unwrap())]}),
        *expected
    );
}

#[test]
fn deferred_fences_publish_against_pinned_ranges_without_reselecting() {
    use MarkdownUnitCodeParser::{Css, Javascript, Json};

    let reference: Value =
        serde_json::from_str(include_str!("fixtures/markdown_unit_deferred_code.jsonl")).unwrap();
    let rows = reference["rows"].as_array().unwrap();
    let doc = fixture_text(&reference["lines"]);
    let marker = NodeProp::new();
    let property = |label| marker.add(move |node| node.is_top().then_some(label));
    let css = css_language();
    let js = javascript_language(JavascriptOptions::default());
    let json_lang = json_language();
    let loads = Arc::<[AtomicUsize; 3]>::default();
    let slow = replay_load(
        "JSON",
        Json(json_lang.with_node_props(&[property("loaded JSON")])),
        loads.clone(),
        0,
    );
    let later = replay_load(
        "JavaScript",
        Javascript(js.with_node_props(&[property("loaded JS")])),
        loads.clone(),
        1,
    );
    let empty = replay_load(
        "CSS",
        Css(css.with_node_props(&[property("unused CSS")])),
        loads.clone(),
        2,
    );
    let selections = Arc::new(AtomicUsize::new(0));
    let resolver = Arc::new({
        let (slow, later, empty) = (slow.clone(), later.clone(), empty.clone());
        let css = Css(css.with_node_props(&[property("ready CSS")]));
        let count = selections.clone();
        move |word: &[u16]| {
            count.fetch_add(1, Ordering::Relaxed);
            match word {
                [0xd800, 115, 108, 111, 119] => Some(MarkdownUnitCodeChoice::Load(slow.clone())),
                [108, 97, 116, 101, 114] => Some(MarkdownUnitCodeChoice::Load(later.clone())),
                [101, 109, 112, 116, 121] => Some(MarkdownUnitCodeChoice::Load(empty.clone())),
                [99, 115, 115] => Some(MarkdownUnitCodeChoice::Ready(css.clone())),
                _ => None,
            }
        }
    });
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            markdown_utf16_with_deferred_code_languages(
                MarkdownConfig::default(),
                resolver,
                Some(Json(
                    json_lang.with_node_props(&[property("fallback JSON")]),
                )),
            ),
            markdown_data_facet_utf16().of_utf16(marked_data('M')),
            css.utf16_data(marked_data('C')),
            js.utf16_data(marked_data('J')),
            json_lang.utf16_data(marked_data('N')),
        ]),
    )
    .unwrap();
    let retained = state.clone();
    let initial = markdown_syntax_utf16(&state).unwrap().unwrap();
    let pending = initial.pending_code_overlays();
    assert_eq!(pending.len(), 4);
    assert!(Arc::ptr_eq(pending[0].load(), pending[2].load()));
    assert!(pending[3].included_ranges().is_empty());
    assert!(
        pending
            .iter()
            .all(|pending| pending.load().support().is_none())
    );
    assert!(
        prepare_markdown_code_refresh_utf16(&state)
            .unwrap()
            .is_none()
    );
    snapshot(&state, &marker, &rows[0]);
    let prefix: Vec<u16> = serde_json::from_value(reference["prefix"].clone()).unwrap();
    let change = ChangeSet::of(
        state.text().len(),
        [Change::new(0..0, state.to_text(&prefix).unwrap())],
    )
    .unwrap();
    state = state.update(&change, None).unwrap().state;
    snapshot(&state, &marker, &rows[1]);
    let previous = markdown_syntax_utf16(&state).unwrap().unwrap();
    let old_colors = previous.highlights(0..state.text().len()).unwrap().count();
    let selected = selections.load(Ordering::Relaxed);
    for (index, load) in [slow, empty, later].into_iter().enumerate() {
        load.pending_load()
            .unwrap()
            .now_or_never()
            .unwrap()
            .unwrap();
        let candidate = prepare_markdown_code_refresh_utf16(&state)
            .unwrap()
            .unwrap();
        assert!(candidate.plan().changes.is_empty());
        assert_eq!(
            candidate
                .plan()
                .annotation(Transaction::add_to_history_annotation()),
            Some(&false)
        );
        let updated = candidate.apply().unwrap().state;
        let published = markdown_syntax_utf16(&updated).unwrap().unwrap();
        assert!(ptr::eq(
            previous.code_overlays()[0].tree(),
            published.code_overlays()[1].tree()
        ));
        assert_eq!(selections.load(Ordering::Relaxed), selected);
        snapshot(&updated, &marker, &rows[index + 2]);
        state = updated;
    }
    let published = markdown_syntax_utf16(&state).unwrap().unwrap();
    assert_ne!(
        published.highlights(0..state.text().len()).unwrap().count(),
        old_colors
    );
    assert_eq!(
        previous.highlights(0..state.text().len()).unwrap().count(),
        old_colors
    );
    assert!(published.pending_code_overlays().is_empty());
    assert!(
        prepare_markdown_code_refresh_utf16(&state)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        json!(loads.each_ref().map(|count| count.load(Ordering::Relaxed))),
        reference["calls"]
    );
    snapshot(&retained, &marker, &rows[5]);
}

#[test]
fn catalog_lookup_does_not_start_the_selected_load() {
    let calls = Arc::<[AtomicUsize; 3]>::default();
    let javascript = replay_load(
        "JavaScript",
        MarkdownUnitCodeParser::Javascript(
            javascript_language(JavascriptOptions::default()).clone(),
        ),
        calls.clone(),
        0,
    );
    let json = replay_load(
        "JSON",
        MarkdownUnitCodeParser::Json(json_language().clone()),
        calls.clone(),
        1,
    );
    let resolve = markdown_code_catalog_loads_utf16([javascript.clone(), json.clone()]);
    let word = [0xd800, 91, 74, 115, 93];
    let Some(MarkdownUnitCodeChoice::Load(found)) = resolve(&word) else {
        panic!("expected the short JavaScript alias")
    };
    assert!(Arc::ptr_eq(&javascript, &found));
    assert!(javascript.pending_load().is_none());
    assert!(json.pending_load().is_none());
    let line = [vec![96; 3], word.to_vec(), vec![32, 111, 112, 116]].concat();
    let doc = Text::from_lines(&[&line, &[120], &[96, 96, 96]]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        markdown_utf16_with_deferred_code_languages(MarkdownConfig::default(), resolve, None),
    )
    .unwrap();
    let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(syntax.pending_code_overlays().len(), 1);
    assert!(Arc::ptr_eq(
        syntax.pending_code_overlays()[0].load(),
        &javascript
    ));
    assert!(javascript.pending_load().is_some());
    assert_eq!(
        calls.each_ref().map(|count| count.load(Ordering::Relaxed)),
        [1, 0, 0]
    );
}

#[test]
fn failed_load_retries_on_edit_and_a_filtered_refresh_keeps_the_prior_snapshot() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let load = Arc::new(MarkdownUnitCodeLoad::new(description("JSON"), {
        let attempts = attempts.clone();
        move |description| {
            if attempts.fetch_add(1, Ordering::Relaxed) == 0 {
                std::future::ready(Err(UnavailableLanguage {
                    name: description.name,
                    source: description.source,
                }))
            } else {
                std::future::ready(Ok(MarkdownUnitCodeParser::Json(json_language().clone())))
            }
        }
    }));
    let filter = Arc::new(AtomicBool::new(true));
    let state = EditorState::new_with_extensions(
        TextInput::Text(&Text::from_lines(&[&[96, 96, 96, 120], &[49], &[96, 96, 96]]).unwrap()),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_transaction_filter({
                    let filter = filter.clone();
                    move |_, mut plan| {
                        if plan.changes.is_empty() && filter.load(Ordering::Relaxed) {
                            plan.effects.clear();
                        }
                        Ok(TransactionFilterResult::Transaction(plan))
                    }
                })
                .into(),
            markdown_utf16_with_deferred_code_languages(
                MarkdownConfig::default(),
                Arc::new({
                    let load = load.clone();
                    move |_| Some(MarkdownUnitCodeChoice::Load(load.clone()))
                }),
                Some(MarkdownUnitCodeParser::Css(css_language().clone())),
            ),
        ]),
    )
    .unwrap();
    assert!(
        load.pending_load()
            .unwrap()
            .now_or_never()
            .unwrap()
            .is_err()
    );
    assert!(
        prepare_markdown_code_refresh_utf16(&state)
            .unwrap()
            .is_none()
    );
    let change = ChangeSet::of(
        state.text().len(),
        [Change::new(5..6, Text::from_units(&[50]).unwrap())],
    )
    .unwrap();
    let state = state.update(&change, None).unwrap().state;
    let pending = markdown_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(pending.pending_code_overlays().len(), 1);
    assert!(pending.code_overlays().is_empty());
    assert_eq!(attempts.load(Ordering::Relaxed), 2);
    load.pending_load()
        .unwrap()
        .now_or_never()
        .unwrap()
        .unwrap();
    let blocked = prepare_markdown_code_refresh_utf16(&state)
        .unwrap()
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &pending,
        &markdown_syntax_utf16(&blocked).unwrap().unwrap()
    ));
    filter.store(false, Ordering::Relaxed);
    let refreshed = prepare_markdown_code_refresh_utf16(&blocked)
        .unwrap()
        .unwrap();
    // If someone reuses the effect on a different accepted document, ignore it.
    let stale = refreshed.plan().clone();
    let change = ChangeSet::of(
        state.text().len(),
        [Change::new(5..6, Text::from_units(&[51]).unwrap())],
    )
    .unwrap();
    let edited = blocked.update(&change, None).unwrap().state;
    let current = markdown_syntax_utf16(&edited).unwrap().unwrap();
    let unchanged = stale.apply(&edited).unwrap().state;
    assert!(Arc::ptr_eq(
        &current,
        &markdown_syntax_utf16(&unchanged).unwrap().unwrap()
    ));
    assert!(
        markdown_syntax_utf16(&refreshed.apply().unwrap().state)
            .unwrap()
            .unwrap()
            .pending_code_overlays()
            .is_empty()
    );
}
