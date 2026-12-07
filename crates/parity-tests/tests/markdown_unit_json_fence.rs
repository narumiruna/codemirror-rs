use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData, Transaction,
    language::{
        html::html_language,
        json::json_syntax_utf16,
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxNode, cursor_lr_syntax_utf16,
            select_lr_syntax_utf16, unit_highlight_snapshot,
        },
        markdown::{
            MarkdownConfig, MarkdownJsonFence, MarkdownSyntaxSource, MarkdownUnitNode,
            MarkdownUnitSyntax, commonmark_utf16_extension, markdown_syntax_utf16,
            markdown_utf16_extension, markdown_utf16_with_json_fence,
            select_markdown_parent_syntax_utf16,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::{JsonLanguage, json_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionPlan, TransactionSpec,
        close_brackets::{CloseBracketData, close_brackets, insert_bracket},
        commands::insert_newline_and_indent,
    },
};
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/markdown_unit_json_fence.jsonl");

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn stored(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn configured(word: &str, language: JsonLanguage) -> Extension {
    markdown_utf16_with_json_fence(
        MarkdownConfig::default(),
        MarkdownJsonFence::new(word, language),
    )
}

fn editor(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn reconfigure(state: &EditorState, slot: &Compartment, extension: Extension) -> EditorState {
    state
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(extension)],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

fn at_caret(state: &EditorState, at: usize) -> EditorState {
    state
        .prepare_transaction(&[TransactionSpec {
            selection: Some(&EditorSelection::single(at, at)),
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

fn replay_input(state: &EditorState, probes: &Value) {
    let state = state
        .prepare_transaction(&[TransactionSpec {
            effects: &[close_brackets().append()],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    for probe in probes.as_array().unwrap() {
        let at = probe["at"].as_u64().unwrap() as usize;
        let current = at_caret(&state, at);
        let result = |plan: Option<TransactionPlan>| {
            plan.map_or(Value::Null, |plan| {
                let result = plan.apply(&current).unwrap().state;
                json!({"lines": result.text().to_lines(), "head": result.selection().main().head()})
            })
        };
        assert_eq!(
            result(insert_bracket(&current, &[u16::from(b'"')]).unwrap()),
            probe["quote"],
            "quote at {at}"
        );
        if let Some(newline) = probe.get("newline") {
            assert_eq!(
                &result(insert_newline_and_indent(&current).unwrap()),
                newline,
                "newline at {at}"
            );
        }
    }
}

fn replay_selection(state: &EditorState, probes: &Value) {
    let record = |plan: Option<&TransactionPlan>| {
        plan.map_or(Value::Null, |plan| {
            assert!(plan.changes.is_empty());
            let next = plan.selection.as_ref().unwrap().main();
            let assoc = match next.assoc() { Some(Assoc::After) => 1, Some(Assoc::Before) => -1, None => 0 };
            json!({"range": [next.anchor(), next.head()], "assoc": assoc, "undirectional": next.undirectional(),
                "event": plan.annotation(Transaction::user_event_annotation()), "scroll": plan.scroll_into_view})
        })
    };
    for probe in probes.as_array().unwrap() {
        let at = probe["at"].as_u64().unwrap() as usize;
        let initial = at_caret(state, at);
        for (i, expected) in probe["motion"].as_array().unwrap().iter().enumerate() {
            let side = if i % 2 == 0 {
                Assoc::Before
            } else {
                Assoc::After
            };
            let plan = if i < 2 {
                cursor_lr_syntax_utf16(&initial, side)
            } else {
                select_lr_syntax_utf16(&initial, side)
            }
            .unwrap();
            assert_eq!(record(plan.as_ref()), *expected, "motion {i} at {at}");
        }
        let mut current = initial;
        for expected in probe["parents"].as_array().unwrap() {
            let plan = select_markdown_parent_syntax_utf16(&current).unwrap();
            assert_eq!(record(plan.as_ref()), *expected, "parent at {at}");
            if let Some(plan) = plan {
                current = plan.apply(&current).unwrap().state;
            }
        }
    }
}

fn outer_rows(node: MarkdownUnitNode<'_>, depth: usize, rows: &mut Vec<Value>) {
    rows.push(json!([depth, node.kind().name(), bounds(node.range())]));
    for child in node.children() {
        outer_rows(child, depth + 1, rows);
    }
}

fn json_rows(node: SyntaxNode<'_>, depth: usize, rows: &mut Vec<Value>) {
    let range = node.range();
    rows.push(json!([depth, node.name(), range.start, range.end]));
    for child in node.children() {
        json_rows(child, depth + 1, rows);
    }
}

fn overlay_snapshot(state: &EditorState, marker: &NodeProp<&'static str>) -> Value {
    let stock = json_language();
    let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
    assert!(matches!(syntax.source(), MarkdownSyntaxSource::Stored(text) if text == state.text()));
    assert!(json_syntax_utf16(state).unwrap().is_none());
    let overlays: Vec<_> = syntax
        .json_overlays()
        .iter()
        .map(|overlay| {
            let mut nodes = Vec::new();
            json_rows(overlay.root_in_source(), 0, &mut nodes);
            json!({
                "host": bounds(overlay.host_range()),
                "ranges": overlay.included_ranges().iter().cloned().map(bounds).collect::<Vec<_>>(),
                "nodes": nodes,
                "marker": overlay.root_in_source().node_type().unwrap().prop(marker),
            })
        })
        .collect();
    let active: String = (0..=state.text().len())
        .map(|at| {
            let sides = [Assoc::Before, Assoc::After].map(|side| {
                let active = stock.is_active_at_utf16(state, at, side).unwrap();
                assert_eq!(
                    syntax.json_overlay_at(at, side).is_some(),
                    active,
                    "{at} {side:?}"
                );
                let data = state
                    .language_data_at::<&str>("fenceProbe", at, side)
                    .unwrap();
                assert_eq!(
                    data,
                    if active { vec!["json"] } else { vec![] },
                    "{at} {side:?}"
                );
                if active {
                    let brackets = state
                        .language_data_at::<CloseBracketData>("closeBrackets", at, side)
                        .unwrap();
                    assert_eq!(brackets.len(), 1);
                    assert_eq!(
                        brackets[0].brackets.as_deref(),
                        Some(&[vec![91], vec![123], vec![34]][..])
                    );
                }
                u8::from(active)
            });
            char::from(b'0' + sides[0] * 2 + sides[1])
        })
        .collect();
    let regions = stock
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(bounds)
        .collect::<Vec<_>>();
    let paint = unit_highlight_snapshot(state).unwrap().unwrap();
    for overlay in syntax.json_overlays() {
        for span in overlay.included_ranges() {
            assert_eq!(
                paint.highlight_context(span.clone()),
                overlay.tree().highlight_context()
            );
        }
        for ranges in overlay
            .included_ranges()
            .windows(2)
            .filter(|rs| rs[0].end < rs[1].start)
        {
            assert_ne!(
                paint.highlight_context(ranges[0].end..ranges[1].start),
                overlay.tree().highlight_context()
            );
            assert!(
                paint
                    .highlight_context(ranges[0].end - 1..ranges[1].start + 1)
                    .is_none()
            );
        }
    }
    let mut highlights: Vec<(usize, usize, String)> = Vec::new();
    for run in paint.highlights(0..state.text().len()).unwrap() {
        let style = run
            .tags
            .iter()
            .map(|tag| tag.name())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(last) = highlights
            .last_mut()
            .filter(|last| last.1 == run.range.start && last.2 == style)
        {
            last.1 = run.range.end;
        } else {
            highlights.push((run.range.start, run.range.end, style));
        }
    }
    let folds: Vec<_> = (1..=state.text().line_count())
        .map(|n| foldable(state, state.text().line(n).unwrap().range).map(bounds))
        .collect();
    let mut brackets = Vec::new();
    let normal = IndentContext::new(state, IndentOptions::default()).unwrap();
    let mut indents = Vec::new();
    for at in 0..=state.text().len() {
        for (side, dir) in [(Assoc::Before, -1), (Assoc::After, 1)] {
            if let Some(found) = match_brackets(state, at, side, BracketConfig::default()).unwrap()
            {
                brackets.push(json!([
                    at,
                    dir,
                    bounds(found.start),
                    found.end.map(bounds),
                    found.matched
                ]));
            }
        }
        let simulated = IndentContext::new(
            state,
            IndentOptions {
                simulate_break: Some(at),
                simulate_double_break: true,
                ..Default::default()
            },
        )
        .unwrap();
        indents.push([&normal, &simulated].map(|context| get_indentation(context, at).unwrap()));
    }
    json!({"overlays": overlays, "regions": regions, "active": active, "highlights": highlights, "folds": folds,
        "brackets": brackets, "indents": indents})
}

#[test]
fn replays_pinned_markdown_code_languages_and_json_metadata() {
    let mut rows = REPLAY
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-markdown",
        "@lezer/markdown",
        "@codemirror/lang-json",
        "@lezer/json",
    ] {
        assert!(packages.iter().any(|package| package["name"] == name));
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        for key in ["name", "version", "integrity", "commit"] {
            assert_eq!(package[key], pin[key]);
        }
    }

    let stock = json_language();
    let marker = NodeProp::new();
    let language = stock
        .with_node_props(&[marker.add(|row| (row.name() == "JsonText").then_some("configured"))]);
    for row in rows {
        let doc = stored(&serde_json::from_value::<Vec<Vec<u16>>>(row["lines"].clone()).unwrap());
        let slot = Compartment::new();
        let start = editor(
            &doc,
            Extension::group([
                slot.of(configured("jj", language.clone())),
                stock.utf16_data(LanguageData::default().with("fenceProbe", "json")),
            ]),
        );
        let unmounted =
            MarkdownUnitSyntax::parse(MarkdownSyntaxSource::Stored(doc.clone())).unwrap();
        assert!(unmounted.json_overlays().is_empty());
        let mut outer = Vec::new();
        outer_rows(unmounted.root(), 0, &mut outer);
        for variant in row["variants"].as_array().unwrap() {
            let step = variant["name"].as_str().unwrap();
            let state = match step {
                "configured" | "retained" => start.clone(),
                "reconfigured" => reconfigure(&start, &slot, configured("json", stock.clone())),
                "default" => reconfigure(&start, &slot, markdown_utf16_extension()),
                "parse-only" => reconfigure(&start, &slot, commonmark_utf16_extension()),
                _ => panic!("unknown step {step}"),
            };
            let actual = overlay_snapshot(&state, &marker);
            for (key, expected) in variant
                .as_object()
                .unwrap()
                .iter()
                .filter(|(key, _)| *key != "name")
            {
                if key == "input" {
                    replay_input(&state, expected);
                } else if key == "selection" {
                    replay_selection(&state, expected);
                } else if key == "indents" {
                    for (at, want) in expected.as_array().unwrap().iter().enumerate() {
                        assert_eq!(
                            &actual[key][at], want,
                            "{} {step} {key} at {at}",
                            row["name"]
                        );
                    }
                } else {
                    assert_eq!(&actual[key], expected, "{} {step} {key}", row["name"]);
                }
            }
            let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
            let mut got = Vec::new();
            outer_rows(syntax.root(), 0, &mut got);
            assert_eq!(got, outer, "{} {step}", row["name"]);
            if row["name"] == "quoted" {
                let html = html_language().find_regions_utf16(&state).unwrap();
                assert_eq!(html.is_empty(), step == "parse-only");
            }
        }
        if let Some(offset) = row["strictError"].as_u64() {
            let strict = stock.configure(Some(true), None);
            let previous = markdown_syntax_utf16(&start).unwrap().unwrap();
            let ranges = previous.json_overlays()[0].included_ranges();
            assert!(matches!(strict.parse_utf16_ranges(&doc.to_units(), ranges),
                Err(ParseError::UnexpectedToken { offset: got, .. }) if got == offset as usize));
            let change = slot.reconfigure(configured("jj", strict));
            let error = start
                .prepare_transaction(&[TransactionSpec {
                    effects: &[change],
                    ..Default::default()
                }])
                .and_then(|transaction| transaction.apply())
                .err()
                .unwrap();
            assert!(matches!(error, EditError::Configuration(
                ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {offset: got,..})
            ) if got == offset as usize));
            assert_eq!(start.text(), &doc);
            assert_eq!(previous.json_overlays().len(), 1);
        }
    }
}

#[test]
fn recovery_work_limit_keeps_outer_syntax_and_other_mounts() {
    let stock = json_language();
    let body = "[".repeat(1500) + "0" + &",]]".repeat(1500);
    let doc = stored(
        &["# x", "", "```jj", "[]", "```", "", "```jj", &body, "```"]
            .map(|line| line.encode_utf16().collect()),
    );
    let oversized = doc.line(8).unwrap().range;
    let error = stock
        .parse_utf16_ranges(&doc.to_units(), std::slice::from_ref(&oversized))
        .unwrap_err();
    // Recording the initial LR tape spends work before recovery takes over.
    assert_eq!(
        error,
        ParseError::LimitExceeded {
            offset: oversized.start + 2724,
        }
    );
    let state = editor(&doc, configured("jj", stock.clone()));
    let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(syntax.root().range(), 0..doc.len());
    let regions = stock.find_regions_utf16(&state).unwrap();
    assert_eq!(regions, vec![doc.line(4).unwrap().range]);
    assert_eq!(syntax.json_overlays().len(), 1);
}

#[test]
fn edits_and_parser_identity_republish_only_the_current_snapshot() {
    let stock = json_language();
    let strict = stock.configure(Some(true), None);
    let doc = stored(&["```jj", "[0]", "```"].map(|line| line.encode_utf16().collect()));
    let slot = Compartment::new();
    let start = editor(&doc, slot.of(configured("jj", strict.clone())));
    let original = markdown_syntax_utf16(&start).unwrap().unwrap();
    let same = reconfigure(&start, &slot, configured("jj", strict));
    assert!(Arc::ptr_eq(
        &original,
        &markdown_syntax_utf16(&same).unwrap().unwrap()
    ));

    let change = ChangeSet::of(doc.len(), [Change::new(7..8, stored(&[vec![44]]))]).unwrap();
    let rejected = start
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&change)),
            ..TransactionSpec::default()
        }])
        .and_then(|transaction| transaction.apply())
        .err()
        .unwrap();
    assert!(matches!(
        rejected,
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset: 7, .. }
        ))
    ));
    assert_eq!(start.text(), &doc);
    assert_eq!(original.json_overlays().len(), 1);

    let data = LanguageFacet::new(None);
    let changed = stock.with_node_props(&[LANGUAGE_DATA.add({
        let data = data.clone();
        move |row| (row.name() == "JsonText").then(|| Some(data.clone()))
    })]);
    let reconfigured = reconfigure(
        &start,
        &slot,
        Extension::group([
            configured("jj", changed),
            data.of_utf16(LanguageData::default().with("fenceProbe", "custom")),
        ]),
    );
    let recovered = reconfigured.update(&change, None).unwrap().state;
    assert_eq!(
        markdown_syntax_utf16(&recovered)
            .unwrap()
            .unwrap()
            .json_overlays()
            .len(),
        1
    );
    assert_eq!(
        recovered
            .language_data_at::<&str>("fenceProbe", 7, Assoc::Before)
            .unwrap(),
        ["custom"]
    );
    assert!(
        !stock
            .is_active_at_utf16(&recovered, 7, Assoc::Before)
            .unwrap()
    );
    assert!(stock.find_regions_utf16(&recovered).unwrap().is_empty());
}
