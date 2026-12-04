use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, Transaction, TransactionCoordinates,
    language::{
        angular::{angular_extension, angular_utf16_extension},
        html::{auto_close_tag_input_utf16 as html_close, html_language},
        javascript::{
            JavascriptOptions, auto_close_tag_input_utf16 as jsx_close, javascript_language,
        },
        jinja::{close_percent_brace_input_utf16, jinja_language},
        liquid::liquid_language,
        php::php_language,
        vue::{vue_extension, vue_utf16_extension},
    },
    language_data::xml_language,
    utf16::{
        Change, ChangePermission, ChangeSet, Compartment, EditorSelection, EditorState, Extension,
        SelectionRange, StateConfig, Text, TextInput, TransactionFilterResult, TransactionPlan,
        view::{EditorView, update_listener},
    },
};
use serde_json::{Value, json};

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn tag_closing_reads_the_accepted_default_and_publishes_one_update() {
    check_input_rows(include_str!("fixtures/unit_tag_input_route.jsonl"));
}

#[test]
fn stock_template_bundles_route_tag_input_on_both_snapshots() {
    check_input_rows(include_str!("fixtures/template_unit_tag_input.jsonl"));
}

#[test]
fn sparse_template_html_routes_tag_input_outside_its_gaps() {
    check_input_rows(include_str!(
        "fixtures/sparse_template_unit_tag_input.jsonl"
    ));
}

fn check_input_rows(rows: &str) {
    let user_event = Transaction::user_event_annotation();
    for line in rows.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let language = row["language"].as_str().unwrap();
        let name = format!("{language}: {}", row["name"].as_str().unwrap());
        let mode = row["mode"].as_str().unwrap().to_owned();
        let [from, to]: [usize; 2] = serde_json::from_value(row["at"].clone()).unwrap();
        let slot = Compartment::new();
        let switch_to = match (mode.as_str(), language) {
            ("switch-xml", _) => xml_language().utf16_extension(),
            ("switch", "vue") => angular_extension(),
            ("switch", "angular") => vue_extension(),
            _ => Extension::default(),
        };
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let batches = Arc::new(Mutex::new(Vec::new()));
        let separator = row.get("separator").map_or_else(
            || vec![124, 124],
            |value| serde_json::from_value::<Vec<u16>>(value.clone()).unwrap(),
        );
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
                let mode = mode.clone();
                let slot = slot.clone();
                move |_, plan| {
                    if let Some(event) = plan.annotation(user_event) {
                        hooks.lock().unwrap().push(format!("filter:{event}"));
                    }
                    if plan.is_user_event("input.type") {
                        let length = plan.changes.new_length();
                        let rewrite = if matches!(mode.as_str(), "switch" | "switch-xml") {
                            let mut rewrite = TransactionPlan::new(ChangeSet::of(length, [])?);
                            rewrite.effects.push(slot.reconfigure(switch_to.clone()));
                            rewrite
                        } else {
                            let (range, insert) = match mode.as_str() {
                                "rename" => (from - 1..from, "z"),
                                "raw-name" => (from - 1..from, "script"),
                                "remove-key" => (from..from + 1, " "),
                                "wrap" => (0..0, "<script>"),
                                "unwrap" => (0..length, "<x>"),
                                _ => return Ok(TransactionFilterResult::Transaction(plan)),
                            };
                            let units: Vec<_> = insert.encode_utf16().collect();
                            let changes = ChangeSet::of(
                                length,
                                [Change::new(range, Text::from_units(&units)?)],
                            )?;
                            let mut rewrite = TransactionPlan::new(changes);
                            if mode == "unwrap" {
                                rewrite.selection = Some(EditorSelection::single(3, 3));
                            }
                            rewrite
                        };
                        return Ok(TransactionFilterResult::Specs(vec![
                            (TransactionCoordinates::Original, plan),
                            (TransactionCoordinates::Sequential, rewrite),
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
        let percent = row["input"].get(0).and_then(Value::as_u64) == Some(u64::from(b'%'));
        let attachment = match language {
            "jinja" | "liquid" | "php" if percent => Extension::default(),
            "html" => html_language().with_css_mounts().utf16_extension(),
            "mounted-jsx" => html_language().with_stock_mounts().utf16_extension(),
            "jsx" | "tsx" | "plain-js" => javascript_language(JavascriptOptions {
                jsx: language != "plain-js",
                typescript: language == "tsx",
            })
            .utf16_extension(),
            "vue" if mode == "bare" => vue_utf16_extension(),
            "angular" if mode == "bare" => angular_utf16_extension(),
            "vue" => vue_extension(),
            "angular" => angular_extension(),
            "jinja" => jinja_language().with_html_overlay().utf16_extension(),
            "liquid" => liquid_language().with_html_overlay().utf16_extension(),
            "php" => php_language().with_stock_html_overlay().utf16_extension(),
            _ => panic!("unknown language {language}"),
        };
        let ranges: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let doc = text(&row["lines"]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::new(
                ranges
                    .into_iter()
                    .map(|[a, h]| SelectionRange::new(a, h))
                    .collect(),
                0,
            )
            .unwrap(),
            Extension::group([
                config.into(),
                slot.of(attachment),
                if mode == "bare" || matches!(language, "angular" | "vue") {
                    Extension::default()
                } else if matches!(language, "jinja" | "liquid") {
                    Extension::group([html_close(), close_percent_brace_input_utf16()])
                } else if matches!(language, "html" | "php") {
                    html_close()
                } else {
                    jsx_close()
                },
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
        let mut view = EditorView::new(state.clone());
        let inserted = text(&json!([row["input"]]));
        let update = view
            .apply_input(from..to, &inserted, None)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
            .unwrap();
        let mut current = &state;
        let mut steps = Vec::new();
        for step in update.transactions() {
            assert!(
                step.start().same_snapshot(current),
                "{name}: starting snapshot"
            );
            let transaction = step.transaction();
            current = &transaction.state;
            let ranges: Vec<_> = current
                .selection()
                .ranges()
                .iter()
                .map(|r| {
                    let side = match r.assoc() {
                        Some(Assoc::Before) => -1,
                        Some(Assoc::After) => 1,
                        None => 0,
                    };
                    json!([r.anchor(), r.head(), side])
                })
                .collect();
            steps.push(json!({
                "lines": current.text().to_lines(), "ranges": ranges,
                "event": transaction.annotation(user_event), "scroll": transaction.scroll_into_view,
            }));
        }
        let hooks = hooks.lock().unwrap();
        assert_eq!(json!(steps), row["steps"], "{name}: steps");
        assert_eq!(json!(*hooks), row["hooks"], "{name}: hooks");
        if let Some(expected) = row["htmlBefore"].as_bool() {
            let html = html_language();
            let actual = html
                .is_active_at_utf16(&state, from, Assoc::Before)
                .unwrap();
            assert_eq!(actual, expected, "{name}: original route");
            let accepted = &update.transactions()[0].transaction().state;
            let routes: Vec<_> = accepted
                .selection()
                .ranges()
                .iter()
                .map(|r| {
                    html.is_active_at_utf16(accepted, r.head(), Assoc::Before)
                        .unwrap()
                })
                .collect();
            assert_eq!(
                json!(routes),
                row["acceptedHtml"],
                "{name}: accepted routes"
            );
        }
        assert_eq!(*batches.lock().unwrap(), [steps.len()], "{name}: batches");
        assert_eq!(
            &update.changes().apply(state.text()).unwrap(),
            view.state().text()
        );
        assert_eq!(state.text(), &doc);
    }
}

#[test]
fn template_tag_input_publishes_neither_step_when_strict_syntax_rejects() {
    let units: Vec<_> = "<x title=foo".encode_utf16().collect();
    let at = units.len();
    let key = Text::from_units(&[62]).unwrap();
    for bundle in [vue_extension(), angular_extension()] {
        for fail_on in ["input.type", "input.complete"] {
            let slot = Compartment::new();
            let parser = slot.of(bundle.clone());
            let config = StateConfig::default().with_transaction_filter(move |_, mut plan| {
                if plan.is_user_event(fail_on) {
                    let strict = xml_language().configure(Some(true), None).utf16_extension();
                    plan.effects.push(slot.reconfigure(strict));
                }
                Ok(TransactionFilterResult::Transaction(plan))
            });
            let start = EditorState::new_with_extensions(
                TextInput::Units(&units),
                EditorSelection::single(at, at),
                Extension::group([config.into(), parser]),
            )
            .unwrap();
            let mut view = EditorView::new(start.clone());
            assert!(
                matches!(
                    view.apply_input(at..at, &key, None),
                    Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                        _
                    )))
                ),
                "{fail_on}"
            );
            assert!(view.state().same_snapshot(&start), "{fail_on}");
        }
    }
}
