use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Assoc, EditError, Transaction, TransactionCoordinates,
    language::{
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser, MarkdownUnitConfig,
            markdown_utf16_configured,
        },
        xml::{XmlUnitViewport, auto_close_tag_input_utf16, xml_syntax_utf16},
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::xml_language,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, EditorSelection, EditorState,
        Extension, SelectionRange, StateConfig, Text, TextInput, TransactionFilterResult,
        TransactionPlan,
        view::{EditorView, update_listener},
    },
};
use serde_json::{Value, json};

fn text(value: Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn routed_xml_closure_uses_the_same_filtered_default_and_two_transactions() {
    for line in include_str!("fixtures/xml_unit_input_route.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        replay_route(&row, Mode::Direct);
        if row["scope"].is_null() {
            replay_route(&row, Mode::Manual);
            replay_route(&row, Mode::Stock);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Direct,
    Manual,
    Stock,
}

fn replay_route(row: &Value, attachment: Mode) {
    let name = format!("{} ({attachment:?})", row["name"]);
    let mode = row["mode"].as_str().unwrap().to_owned();
    let ranges: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
    let [from, to]: [usize; 2] = serde_json::from_value(row["at"].clone()).unwrap();
    let hooks = Arc::new(Mutex::new(Vec::new()));
    let publications = Arc::new(Mutex::new(Vec::new()));
    let user_event = Transaction::user_event_annotation();
    let config = StateConfig::new(&[124, 124], true)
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
            move |_, plan| {
                if let Some(event) = plan.annotation(user_event) {
                    hooks.lock().unwrap().push(format!("filter:{event}"));
                }
                if mode == "rename" && plan.is_user_event("input.type") {
                    let rename = ChangeSet::of(
                        plan.changes.new_length(),
                        [Change::new(from - 1..from, Text::from_lines(&[&[122]])?)],
                    )?;
                    return Ok(TransactionFilterResult::Specs(vec![
                        (TransactionCoordinates::Original, plan),
                        (
                            TransactionCoordinates::Sequential,
                            TransactionPlan::new(rename),
                        ),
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
    let scope = row["scope"].as_str();
    let language = if scope.is_some_and(|scope| scope.starts_with("markdown-")) {
        let parser = MarkdownUnitConfig::default().with_code_languages(MarkdownUnitCodeConfig {
            default_code_language: Some(MarkdownUnitCodeParser::Xml(xml_language().clone())),
            ..MarkdownUnitCodeConfig::default()
        });
        let support = if scope == Some("markdown-support") {
            auto_close_tag_input_utf16()
        } else {
            Extension::default()
        };
        markdown_utf16_configured(
            MarkdownConfig::default(),
            parser.with_default_code_support(support),
        )
    } else if scope.is_some() {
        YamlUnitFrontmatterLanguage::new(|source| xml_language().parse_utf16(source)).extension()
    } else {
        let xml = xml_language();
        match attachment {
            Mode::Direct => xml.utf16_extension(),
            Mode::Manual => xml.viewport_extension_utf16(),
            Mode::Stock => xml.stock_viewport_extension_utf16(NonZeroUsize::new(256).unwrap()),
        }
    };
    let ext = Extension::group([
        config.into(),
        language,
        if matches!(
            scope,
            Some("mounted-bare" | "markdown-bare" | "markdown-support")
        ) {
            Extension::default()
        } else {
            auto_close_tag_input_utf16()
        },
        update_listener({
            let publications = publications.clone();
            move |update| {
                publications
                    .lock()
                    .unwrap()
                    .push(update.transactions().len());
                Ok(())
            }
        }),
    ]);
    let doc = text(row["lines"].clone());
    let start = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::new(
            ranges
                .into_iter()
                .map(|[a, h]| SelectionRange::new(a, h))
                .collect(),
            0,
        )
        .unwrap(),
        ext,
    )
    .unwrap();
    let start = if attachment == Mode::Manual {
        XmlUnitViewport::default()
            .force(&start, doc.len(), 100)
            .unwrap()
            .unwrap()
            .state
    } else {
        start
    };
    if attachment == Mode::Stock {
        assert!(
            xml_syntax_utf16(&start).unwrap().unwrap().complete(),
            "{name}"
        );
    }
    let mut view = EditorView::new(start.clone());
    let insert = text(json!([row["input"].clone()]));
    let update = view
        .apply_input(from..to, &insert, None)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"))
        .unwrap();
    let mut current = &start;
    let mut steps = Vec::new();
    for step in update.transactions() {
        assert!(
            step.start().same_snapshot(current),
            "{name}: source snapshot"
        );
        let tr = step.transaction();
        current = &tr.state;
        let changes = step
            .changes()
            .sections()
            .map(|(old, insert)| {
                insert.map_or_else(
                    || json!(old),
                    |insert| {
                        let mut replacement = vec![json!(old)];
                        if !insert.is_empty() {
                            replacement
                                .extend(insert.to_lines().into_iter().map(|line| json!(line)));
                        }
                        json!(replacement)
                    },
                )
            })
            .collect::<Vec<_>>();
        steps.push(json!({
                "lines": current.text().to_lines(),
                "ranges": current.selection().ranges().iter().map(|r| {
                    let assoc = match r.assoc() { Some(Assoc::Before) => -1, Some(Assoc::After) => 1, None => 0 };
                    json!([r.anchor(), r.head(), assoc])
                }).collect::<Vec<_>>(),
                "changes": changes,
                "event": tr.annotation(user_event),
                "scroll": tr.scroll_into_view,
            }));
    }
    assert_eq!(json!(steps), row["steps"], "{name}: steps");
    assert_eq!(json!(*hooks.lock().unwrap()), row["hooks"], "{name}: hooks");
    assert_eq!(
        *publications.lock().unwrap(),
        [steps.len()],
        "{name}: publications"
    );
    assert!(
        view.state().same_snapshot(current),
        "{name}: accepted snapshot"
    );
    assert_eq!(
        &update.changes().apply(start.text()).unwrap(),
        current.text()
    );
    if attachment == Mode::Manual && !update.changes().is_empty() {
        assert!(
            xml_syntax_utf16(view.state()).unwrap().is_none(),
            "{name}: no private tree"
        );
        assert!(xml_syntax_utf16(&start).unwrap().unwrap().complete());
    }
}

#[test]
fn xml_tag_input_uses_only_the_published_default_tree() {
    for line in include_str!("fixtures/xml_published_input.jsonl").lines() {
        let pin: Value = serde_json::from_str(line).unwrap();
        let prefix = pin["piece"]
            .as_str()
            .unwrap()
            .repeat(pin["count"].as_u64().unwrap() as usize);
        let before = pin["before"].as_str().unwrap();
        let at = prefix.encode_utf16().count() + before.encode_utf16().count();
        let spaces = pin["spaces"].as_u64().unwrap() as usize;
        let tail = " ".repeat(spaces) + pin["after"].as_str().unwrap();
        let source = format!("{prefix}{before}{tail}");
        let source: Vec<_> = source.encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(at, at),
            Extension::group([
                xml_language()
                    .stock_viewport_extension_utf16(NonZeroUsize::new(source.len() * 2).unwrap()),
                auto_close_tag_input_utf16(),
            ]),
        )
        .unwrap();
        let mut viewport = XmlUnitViewport::default();
        let state = if pin["publish"] == true {
            viewport
                .force(&state, source.len(), source.len() * 2)
                .unwrap()
                .map_or(state, |tr| tr.state)
        } else {
            state
        };
        assert_eq!(
            json!(xml_syntax_utf16(&state).unwrap().unwrap().complete()),
            pin["publish"]
        );
        let mut view = EditorView::new(state);
        let key = pin["key"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .collect::<Vec<_>>();
        let update = view
            .apply_input(at..at, &Text::from_lines(&[&key]).unwrap(), None)
            .unwrap()
            .unwrap();
        let mut coverage = Vec::new();
        let events = update
            .transactions()
            .iter()
            .map(|step| {
                coverage.push(
                    xml_syntax_utf16(&step.transaction().state)
                        .unwrap()
                        .unwrap()
                        .parsed_to(),
                );
                step.transaction()
                    .annotation(Transaction::user_event_annotation())
                    .unwrap()
                    .clone()
            })
            .collect::<Vec<_>>();
        assert_eq!(json!(events), pin["events"], "{before}");
        assert_eq!(json!(view.state().selection().main().head()), pin["head"]);
        assert_eq!(json!(coverage), pin["coverage"]);
        let expected =
            prefix + pin["result"].as_str().unwrap() + if spaces == 0 { "" } else { &tail };
        assert_eq!(
            view.state().text().to_units(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
    }
}

#[test]
fn viewport_tag_input_leaves_defaults_without_publication_or_over_budget() {
    for (prefix, publish) in [
        (String::new(), false),
        (" ".repeat(65_534), true),
        (" ".repeat(65_536), true),
        ("<a/>".repeat(6_000), true),
    ] {
        let mut units: Vec<_> = (prefix + "<a").encode_utf16().collect();
        let end = units.len();
        let start = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(end, end),
            Extension::group([
                xml_language().viewport_extension_utf16(),
                auto_close_tag_input_utf16(),
            ]),
        )
        .unwrap();
        let start = if publish {
            XmlUnitViewport::default()
                .force(&start, end, 4 * end)
                .unwrap()
                .unwrap()
                .state
        } else {
            start
        };
        let mut view = EditorView::new(start);
        let update = view
            .apply_input(end..end, &Text::from_lines(&[&[62]]).unwrap(), None)
            .unwrap()
            .unwrap();
        assert_eq!(update.transactions().len(), 1);
        units.push(62);
        assert_eq!(view.state().text().to_units(), units);
        assert!(xml_syntax_utf16(view.state()).unwrap().is_none());
    }
}

#[test]
fn stock_tag_input_does_not_read_syntax_beyond_its_quota() {
    for closing in ["</r>", ""] {
        let source = format!("<r{}{closing}", " ".repeat(4000));
        let mut units: Vec<_> = source.encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(2, 2),
            Extension::group([
                xml_language().stock_viewport_extension_utf16(NonZeroUsize::MIN),
                auto_close_tag_input_utf16(),
            ]),
        )
        .unwrap();
        let initial = xml_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(initial.parsed_to(), 3000);
        assert!(!initial.complete());
        let mut view = EditorView::new(state);
        let update = view
            .apply_input(2..2, &Text::from_lines(&[&[62]]).unwrap(), None)
            .unwrap()
            .unwrap();
        assert_eq!(update.transactions().len(), 1);
        units.insert(2, u16::from(b'>'));
        assert_eq!(view.state().text().to_units(), units);
        let published = xml_syntax_utf16(view.state()).unwrap().unwrap();
        assert_eq!(published.parsed_to(), 0);
        assert!(!published.complete());
    }
}

#[test]
fn a_strict_viewport_preview_error_leaves_the_accepted_default() {
    let strict = xml_language().configure(Some(true), None);
    let doc = Text::from_lines(&[&"<a>&amp;</a>".encode_utf16().collect::<Vec<_>>()]).unwrap();
    let start = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(5, 5),
        Extension::group([
            strict.viewport_extension_utf16(),
            auto_close_tag_input_utf16(),
        ]),
    )
    .unwrap();
    let initial = XmlUnitViewport::default()
        .force(&start, doc.len(), 100)
        .unwrap()
        .unwrap()
        .state;
    let mut view = EditorView::new(initial);
    let update = view
        .apply_input(5..5, &Text::from_lines(&[&[47]]).unwrap(), None)
        .unwrap()
        .unwrap();
    assert_eq!(update.transactions().len(), 1);
    let units = view.state().text().to_units();
    assert_eq!(units, "<a>&a/mp;</a>".encode_utf16().collect::<Vec<_>>());
    assert!(strict.parse_utf16(&units).is_err());
    assert!(xml_syntax_utf16(view.state()).unwrap().is_none());
}

#[test]
fn a_followup_error_does_not_publish_the_default() {
    let config = StateConfig::default().with_candidate_filter(|candidate| {
        if candidate.plan().is_user_event("input.complete") {
            Err(EditError::InvalidRange)
        } else {
            Ok(CandidateFilterResult::Keep)
        }
    });
    let start = EditorState::new_with_extensions(
        TextInput::Units(&[60, 97]),
        EditorSelection::single(2, 2),
        Extension::group([
            config.into(),
            xml_language().utf16_extension(),
            auto_close_tag_input_utf16(),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(start.clone());
    let result = view.apply_input(2..2, &text(json!([[62]])), None);
    assert!(matches!(result, Err(EditError::InvalidRange)));
    assert!(view.state().same_snapshot(&start));
}
