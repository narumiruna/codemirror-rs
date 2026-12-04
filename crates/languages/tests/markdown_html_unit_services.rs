use std::sync::{Arc, Mutex};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSource, CompletionSourceResult, completion_sources_at,
};
use codemirror_languages::language::{
    html::{html_language, utf16::html_completion_source},
    markdown::{
        MarkdownConfig, commonmark_utf16_extension, markdown_completion_source_utf16,
        markdown_utf16_extension, markdown_utf16_with_config,
    },
};
use codemirror_state::{
    Assoc, LanguageData, Transaction, TransactionCoordinates,
    utf16::{
        Change, ChangePermission, ChangeSet, EditorSelection, EditorState, Extension,
        SelectionRange, StateConfig, Text, TextInput, TransactionFilterResult, TransactionPlan,
    },
};
use codemirror_view::view::utf16::{EditorView, update_listener};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_html_unit_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn doc(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn bundle(mode: &str) -> Extension {
    match mode {
        "bare" => commonmark_utf16_extension(),
        "disabled" => markdown_utf16_with_config(MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        }),
        _ => markdown_utf16_extension(),
    }
}

#[test]
fn pinned_markdown_html_sources_keep_their_identity_order_and_results() {
    let mut rows = rows();
    let pins = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for pin in pins["packages"].as_array().unwrap() {
        let expected = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|item| item["name"] == pin["name"])
            .unwrap();
        for key in ["version", "integrity"] {
            assert_eq!(pin[key], expected[key], "{} {key}", pin["name"]);
        }
    }
    let metadata = rows.next().unwrap();
    let samples: Vec<Vec<u16>> = serde_json::from_value(metadata["samples"].clone()).unwrap();
    let separator: Vec<u16> = serde_json::from_value(metadata["separator"].clone()).unwrap();
    let prose = markdown_completion_source_utf16();
    let first: CompletionSource = Arc::new(|_, _, _| Ok(None));
    let last: CompletionSource = Arc::new(|_, _, _| Ok(None));
    let facet = html_language().data_facet();
    let mut stock: Option<CompletionSource> = None;
    for value in rows.filter_map(|row| row.get("completion").cloned()) {
        let name = value["name"].as_str().unwrap();
        let text = doc(&value["lines"]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::new(&separator, false).into(),
                facet.of_utf16(LanguageData::default().with("autocomplete", first.clone())),
                bundle(value["mode"].as_str().unwrap()),
                facet.of_utf16(LanguageData::default().with("autocomplete", last.clone())),
            ]),
        )
        .unwrap();
        for probe in value["probes"].as_array().unwrap() {
            let at = probe["at"].as_u64().unwrap() as usize;
            let where_at = format!("{name} at {at}");
            let before = completion_sources_at(&state, at).unwrap();
            let after: Vec<CompletionSource> = state
                .language_data_at("autocomplete", at, Assoc::After)
                .unwrap();
            for (sources, expected) in [&before, &after]
                .into_iter()
                .zip(probe["routes"].as_array().unwrap())
            {
                assert_eq!(
                    sources.len(),
                    expected.as_array().unwrap().len(),
                    "{where_at} routes {expected}"
                );
                for (source, id) in sources.iter().zip(expected.as_array().unwrap()) {
                    let original = match id.as_str().unwrap() {
                        "first" => &first,
                        "last" => &last,
                        "prose" => prose,
                        "html" => {
                            assert!(!Arc::ptr_eq(source, prose), "{where_at}");
                            assert!(!Arc::ptr_eq(source, html_completion_source()), "{where_at}");
                            stock.get_or_insert_with(|| source.clone())
                        }
                        _ => unreachable!(),
                    };
                    assert!(Arc::ptr_eq(source, original), "{where_at} source {id}");
                }
            }
            for probe in probe["results"].as_array().unwrap() {
                let id = &probe[0];
                let source = if id == "html" {
                    stock.as_ref().unwrap()
                } else {
                    prose
                };
                for (explicit, expected) in
                    [false, true].into_iter().zip(probe[1].as_array().unwrap())
                {
                    let result = source(&state, at, explicit).unwrap();
                    let label = format!("{where_at}, {id}, explicit {explicit}");
                    assert_eq!(result.is_none(), expected.is_null(), "{label}");
                    if let Some(result) = result {
                        check_result(
                            result,
                            &state,
                            expected,
                            &metadata["catalogs"],
                            &samples,
                            &label,
                        );
                    }
                }
            }
        }
    }
    assert!(stock.is_some());
}

fn check_result(
    result: CompletionSourceResult,
    state: &EditorState,
    expected: &Value,
    catalogs: &Value,
    samples: &[Vec<u16>],
    label: &str,
) {
    let to = result.to.unwrap();
    assert_eq!(json!([result.from, to]), expected["range"], "{label} range");
    let range = result.from..to;
    assert_eq!(
        json!(state.slice_doc(range.clone()).unwrap()),
        expected["prefix"],
        "{label} prefix"
    );
    assert!(result.filter && result.commit_characters.is_empty());
    let validity = result.valid_for.as_ref().map(|valid| {
        samples
            .iter()
            .map(|units| valid(units, range.clone(), state))
            .collect::<Vec<_>>()
    });
    assert_eq!(json!(validity), expected["validity"], "{label} validity");
    let options = catalogs[expected["catalog"].as_u64().unwrap() as usize]
        .as_array()
        .unwrap();
    assert_eq!(result.options.len(), options.len(), "{label} options count");
    for (index, (item, expected)) in result.options.iter().zip(options).enumerate() {
        assert!(item.snippet.is_none() && item.commit_characters.is_none());
        let kind = String::from_utf16(item.kind.as_deref().unwrap()).unwrap();
        assert_eq!(
            json!([item.label, kind, item.insert, item.boost]),
            *expected,
            "{label} option {index}"
        );
    }
}

#[test]
fn markdown_html_services_do_not_enter_script_or_style_bodies() {
    let raw = include_str!("fixtures/markdown_stock_html_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == "script and style outer HTML only")
        .unwrap();
    let text = doc(&raw["lines"]);
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        markdown_utf16_extension(),
    )
    .unwrap();
    let html = html_language();
    for line in [2, 6] {
        let at = text.line(line).unwrap().range.start + 1;
        assert!(!html.is_active_at_utf16(&state, at, Assoc::Before).unwrap());
        assert!(
            html_completion_source()(&state, at, true)
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn pinned_markdown_html_input_closes_on_the_accepted_default_in_one_update() {
    let separator: Vec<u16> =
        serde_json::from_value(rows().nth(1).unwrap()["separator"].clone()).unwrap();
    let user_event = Transaction::user_event_annotation();
    for row in rows().filter_map(|row| row.get("input").cloned()) {
        let name = row["name"].as_str().unwrap();
        let mode = row["mode"].as_str().unwrap().to_owned();
        let positions: Vec<usize> = serde_json::from_value(row["positions"].clone()).unwrap();
        let at = positions[0];
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let batches = Arc::new(Mutex::new(Vec::new()));
        let config = StateConfig::new(&separator, true)
            .with_read_only(mode == "read-only")
            .with_candidate_change_filter({
                let mode = mode.clone();
                move |candidate| {
                    let plan = candidate.plan();
                    Ok(
                        if mode == "deny" && plan.is_user_event("input.type")
                            || mode == "deny-close" && plan.is_user_event("input.complete")
                        {
                            ChangePermission::Reject
                        } else {
                            ChangePermission::Allow
                        },
                    )
                }
            })
            .with_transaction_filter({
                let hooks = hooks.clone();
                let rewrite = row["rewrite"].clone();
                move |_, plan| {
                    if let Some(event) = plan.annotation(user_event) {
                        hooks.lock().unwrap().push(format!("filter:{event}"));
                    }
                    if plan.is_user_event("input.type") && !rewrite.is_null() {
                        let changes: Vec<(usize, usize, Vec<u16>)> =
                            serde_json::from_value(rewrite["changes"].clone()).unwrap();
                        let changes = changes
                            .into_iter()
                            .map(|(from, to, units)| {
                                Ok(Change::new(from..to, Text::from_units(&units)?))
                            })
                            .collect::<Result<Vec<_>, codemirror_state::EditError>>()?;
                        let mut extra = TransactionPlan::new(ChangeSet::of(
                            plan.changes.new_length(),
                            changes,
                        )?);
                        if let Some(caret) = rewrite["caret"].as_u64() {
                            extra.selection =
                                Some(EditorSelection::single(caret as usize, caret as usize));
                        }
                        return Ok(TransactionFilterResult::Specs(vec![
                            (TransactionCoordinates::Original, plan),
                            (TransactionCoordinates::Sequential, extra),
                        ]));
                    }
                    Ok(TransactionFilterResult::Transaction(plan))
                }
            })
            .with_optional_candidate_extender({
                let hooks = hooks.clone();
                move |candidate| {
                    if let Some(event) = candidate.plan().annotation(user_event) {
                        hooks.lock().unwrap().push(format!("extend:{event}"));
                    }
                    Ok(None)
                }
            });
        let text = doc(&row["lines"]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::new(
                positions
                    .into_iter()
                    .map(|pos| SelectionRange::new(pos, pos))
                    .collect(),
                0,
            )
            .unwrap(),
            Extension::group([
                bundle(&mode),
                config.into(),
                update_listener({
                    let batches = batches.clone();
                    move |update| {
                        batches.lock().unwrap().push(update.transactions().len());
                        Ok(())
                    }
                }),
            ]),
        )
        .unwrap();
        let units: Vec<u16> = serde_json::from_value(row["key"].clone()).unwrap();
        let mut view = EditorView::new(state.clone());
        let update = view
            .apply_input(at..at, &Text::from_units(&units).unwrap(), None)
            .unwrap()
            .unwrap();
        let html = html_language();
        assert_eq!(
            json!(html.is_active_at_utf16(&state, at, Assoc::Before).unwrap()),
            row["htmlBefore"],
            "{name} initial route"
        );
        let accepted = &update.transactions()[0].transaction().state;
        let routes: Vec<_> = accepted
            .selection()
            .ranges()
            .iter()
            .map(|range| {
                html.is_active_at_utf16(accepted, range.head(), Assoc::Before)
                    .unwrap()
            })
            .collect();
        assert_eq!(json!(routes), row["acceptedHtml"], "{name} accepted routes");
        let mut current = &state;
        let steps: Vec<_> = update
            .transactions()
            .iter()
            .map(|step| {
                assert!(
                    step.start().same_snapshot(current),
                    "{name} starting snapshot"
                );
                let tr = step.transaction();
                current = &tr.state;
                let ranges: Vec<_> = current
                    .selection()
                    .ranges()
                    .iter()
                    .map(|range| {
                        let assoc = match range.assoc() {
                            Some(Assoc::Before) => -1,
                            Some(Assoc::After) => 1,
                            None => 0,
                        };
                        json!([range.anchor(), range.head(), assoc])
                    })
                    .collect();
                json!({"lines": current.text().to_lines(), "ranges": ranges,
                "event": tr.annotation(user_event), "scroll": tr.scroll_into_view})
            })
            .collect();
        assert_eq!(json!(steps), row["steps"], "{name} steps");
        assert_eq!(json!(*hooks.lock().unwrap()), row["hooks"], "{name} hooks");
        assert_eq!(*batches.lock().unwrap(), [steps.len()], "{name} batches");
        assert_eq!(
            &update.changes().apply(state.text()).unwrap(),
            view.state().text(),
            "{name} combined edit"
        );
    }
}
