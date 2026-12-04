use std::{ops::Range, sync::Arc};

use codemirror_languages::language::{
    html::html_language,
    lezer::{ParseError, cursor_lr_syntax_utf16, select_lr_syntax_utf16, unit_highlight_snapshot},
    markdown::{
        MarkdownSyntaxSource, MarkdownUnitNode, MarkdownUnitSyntax, commonmark_utf16_extension,
        markdown_data_facet_utf16, markdown_syntax_utf16, markdown_utf16_extension,
        select_markdown_parent_syntax_utf16,
    },
    utf16::{IndentContext, IndentOptions, foldable, get_indentation},
};
use codemirror_languages::language_data::NativeLanguage;
use codemirror_state::{
    Assoc, LanguageData, Transaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn outer(root: MarkdownUnitNode<'_>) -> Vec<Value> {
    let mut stack = vec![(0, root)];
    let mut nodes = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        let [from, to] = span(node.range());
        nodes.push(json!([depth, node.kind().name(), from, to]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    nodes
}

fn state(text: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn syntax(state: &EditorState) -> Arc<MarkdownUnitSyntax> {
    markdown_syntax_utf16(state).unwrap().unwrap()
}

#[test]
fn markdown_stock_html_matches_pinned_trees_ranges_and_ownership() {
    let mut rows = include_str!("fixtures/markdown_stock_html_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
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
    for row in rows {
        let name = &row["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let html = html_language();
        let editor = state(
            &text,
            Extension::group([
                markdown_utf16_extension(),
                markdown_data_facet_utf16()
                    .of_utf16(LanguageData::default().with("probe", "markdown")),
                html.data_facet()
                    .of_utf16(LanguageData::default().with("probe", "html")),
            ]),
        );
        let stock = syntax(&editor);
        let bare = syntax(&state(&text, commonmark_utf16_extension()));
        let direct = MarkdownUnitSyntax::parse(MarkdownSyntaxSource::Stored(text.clone())).unwrap();
        for syntax in [&*stock, &*bare, &direct] {
            assert_eq!(json!(outer(syntax.root())), row["outer"], "{name} host");
            assert!(matches!(syntax.source(), MarkdownSyntaxSource::Stored(doc) if doc == &text));
        }
        assert!(bare.html_overlays().unwrap().is_empty(), "{name}");
        assert!(direct.html_overlays().unwrap().is_empty(), "{name}");
        let overlays = stock
            .html_overlays()
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        let overlays_json: Vec<_> = overlays.iter().map(|html| {
            let ranges: Vec<_> = html.included_ranges().iter().cloned().map(span).collect();
            let root = html.root_in_source();
            assert!(root.node_type().unwrap().data_facet() == Some(html_language().data_facet()));
            assert_eq!(html.tree().root().range(), 0..root.range().len());
            let mut pending = vec![(0, root)];
            let mut nodes = Vec::new();
            while let Some((depth, node)) = pending.pop() {
                let [from, to] = span(node.range());
                nodes.push(json!([depth, node.term(), node.name(), from, to]));
                pending.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            let [from, to] = span(html.host_range());
            json!({"host": [html.host_kind().name(), from, to], "ranges": ranges, "nodes": nodes})
        }).collect();
        assert_eq!(json!(overlays_json), row["overlays"], "{name} overlays");
        let owners: Vec<_> = (0..=text.len())
            .map(|at| {
                [Assoc::Before, Assoc::After].map(|side| {
                    stock.html_overlay_at(at, side).unwrap().map(|owner| {
                        overlays
                            .iter()
                            .position(|html| std::ptr::eq(html, owner))
                            .unwrap()
                    })
                })
            })
            .collect();
        assert_eq!(json!(owners), row["owners"], "{name} ownership");
        if !row["queries"].is_null() {
            let metadata: Vec<_> = (0..=text.len())
                .map(|at| {
                    [Assoc::Before, Assoc::After].map(|side| {
                        json!({"active": html.is_active_at_utf16(&editor, at, side).unwrap(),
                    "values": editor.language_data_at::<&str>("probe", at, side).unwrap()})
                    })
                })
                .collect();
            let expected = row["queries"]["metadata"].as_array().unwrap();
            assert_eq!(metadata.len(), expected.len(), "{name} metadata count");
            for (at, (actual, expected)) in metadata.iter().zip(expected).enumerate() {
                assert_eq!(&json!(actual), expected, "{name} metadata at {at}");
            }
            let regions: Vec<_> = html
                .find_regions_utf16(&editor)
                .unwrap()
                .into_iter()
                .map(span)
                .collect();
            assert_eq!(json!(regions), row["queries"]["regions"], "{name} regions");
            let competing = [
                [commonmark_utf16_extension(), markdown_utf16_extension()],
                [markdown_utf16_extension(), commonmark_utf16_extension()],
            ]
            .map(|extensions| {
                let candidate = state(&text, Extension::group(extensions));
                html.find_regions_utf16(&candidate)
                    .unwrap()
                    .into_iter()
                    .map(span)
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                json!(competing),
                row["queries"]["competing"],
                "{name} parser precedence"
            );
            let folds: Vec<_> = (1..=text.line_count())
                .map(|n| foldable(&editor, text.line(n).unwrap().range).map(span))
                .collect();
            assert_eq!(json!(folds), row["queries"]["folds"], "{name} folds");
            let normal = IndentContext::new(&editor, IndentOptions::default()).unwrap();
            let indents = row["queries"]["indentation"].as_array().unwrap();
            for (at, expected) in indents.iter().enumerate() {
                let simulated = IndentContext::new(
                    &editor,
                    IndentOptions {
                        simulate_break: Some(at),
                        simulate_double_break: true,
                        ..Default::default()
                    },
                )
                .unwrap();
                let actual =
                    [&normal, &simulated].map(|context| get_indentation(context, at).unwrap());
                assert_eq!(&json!(actual), expected, "{name} indentation at {at}");
            }
            let paint = unit_highlight_snapshot(&editor)
                .unwrap()
                .expect("published Markdown highlights");
            for overlay in overlays {
                for included in overlay.included_ranges() {
                    assert_eq!(
                        paint.highlight_context(included.clone()),
                        overlay.tree().highlight_context(),
                        "{name}: HTML scope"
                    );
                }
                for adjacent in overlay.included_ranges().windows(2) {
                    let gap = adjacent[0].end..adjacent[1].start;
                    assert_eq!(
                        paint.highlight_context(gap).unwrap().language(),
                        NativeLanguage::Markdown.highlight_id(),
                        "{name}: gap scope"
                    );
                    assert!(
                        paint
                            .highlight_context(adjacent[0].end - 1..adjacent[1].start + 1)
                            .is_none(),
                        "{name}: mixed scope"
                    );
                }
            }
            for query in row["queries"]["highlights"].as_array().unwrap() {
                let [from, to]: [usize; 2] = serde_json::from_value(query[0].clone()).unwrap();
                let mut spans: Vec<(usize, usize, String)> = Vec::new();
                for run in paint.highlights(from..to).unwrap() {
                    let paint = run
                        .tags
                        .iter()
                        .map(|tag| tag.name())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if let Some(prev) = spans
                        .last_mut()
                        .filter(|prev| prev.1 == run.range.start && prev.2 == paint)
                    {
                        prev.1 = run.range.end;
                    } else {
                        spans.push((run.range.start, run.range.end, paint));
                    }
                }
                assert_eq!(json!(spans), query[1], "{name} highlights {from}..{to}");
            }
            for probe in row["queries"]["parents"].as_array().unwrap() {
                let [anchor, head]: [usize; 2] =
                    serde_json::from_value(probe["selection"].clone()).unwrap();
                let mut current = EditorState::new_with_extensions(
                    TextInput::Text(&text),
                    EditorSelection::single(anchor, head),
                    markdown_utf16_extension(),
                )
                .unwrap();
                let retained = syntax(&current);
                for expected in probe["steps"].as_array().unwrap() {
                    let actual = select_markdown_parent_syntax_utf16(&current).unwrap().map_or(Value::Null, |plan| {
                        assert!(plan.changes.is_empty());
                        let event = plan.annotation(Transaction::user_event_annotation()).cloned().unwrap();
                        let scroll = plan.scroll_into_view;
                        let result = plan.apply(&current).unwrap();
                        let selection = result.state.selection().main();
                        let actual = json!({"range": [selection.anchor(), selection.head()],
                            "undirectional": selection.undirectional(), "event": event, "scroll": scroll});
                        current = result.state;
                        assert!(Arc::ptr_eq(&retained, &syntax(&current)));
                        actual
                    });
                    assert_eq!(&actual, expected, "{name} parent at {anchor}..{head}");
                }
            }
            for probe in row["queries"]["motion"].as_array().unwrap() {
                let [anchor, head]: [usize; 2] =
                    serde_json::from_value(probe["selection"].clone()).unwrap();
                let current = EditorState::new_with_extensions(
                    TextInput::Text(&text),
                    EditorSelection::single(anchor, head),
                    markdown_utf16_extension(),
                )
                .unwrap();
                for (i, expected) in probe["steps"].as_array().unwrap().iter().enumerate() {
                    let side = if i % 2 == 0 {
                        Assoc::Before
                    } else {
                        Assoc::After
                    };
                    let plan = if i < 2 {
                        cursor_lr_syntax_utf16(&current, side)
                    } else {
                        select_lr_syntax_utf16(&current, side)
                    }
                    .unwrap();
                    let actual = plan.map_or(Value::Null, |plan| {
                        assert!(plan.changes.is_empty());
                        let next = plan.selection.as_ref().unwrap().main();
                        json!({"range": [next.anchor(), next.head()], "assoc": match next.assoc() {
                            None => 0, Some(Assoc::After) => 1, Some(Assoc::Before) => -1,
                        }, "event": plan.annotation(Transaction::user_event_annotation()), "scroll": plan.scroll_into_view})
                    });
                    assert_eq!(&actual, expected, "{name} motion {i} at {anchor}..{head}");
                }
            }
        }
    }
}

#[test]
fn markdown_stock_html_follows_edits_and_support_only_reconfiguration() {
    let slot = Compartment::new();
    let units: Vec<_> = "<div>😀</div>".encode_utf16().collect();
    let text = Text::from_lines(&[&units]).unwrap();
    let start = state(&text, slot.of(markdown_utf16_extension()));
    let original = syntax(&start);
    let html_span =
        |syntax: &MarkdownUnitSyntax| syntax.html_overlays().unwrap()[0].root_in_source().range();
    assert_eq!(html_span(&original), 0..units.len());

    let selection = start
        .prepare_transaction(&[TransactionSpec {
            selection: Some(&EditorSelection::single(6, 6)),
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(&original, &syntax(&selection)));

    let changes = ChangeSet::of(text.len(), [Change::new(6..7, Text::default())]).unwrap();
    let edited = selection
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(edited.text().to_units()[5..6], [0xd83d]);
    assert_eq!(html_span(&syntax(&edited)), 0..units.len() - 1);
    assert_eq!(html_span(&original), 0..units.len());

    let reconfigure = |state: &EditorState, extension| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let bare = reconfigure(&edited, commonmark_utf16_extension());
    assert!(syntax(&bare).html_overlays().unwrap().is_empty());
    let resumed = reconfigure(&bare, markdown_utf16_extension());
    assert_eq!(html_span(&syntax(&resumed)), 0..units.len() - 1);
}

#[test]
fn markdown_stock_html_work_limit_does_not_drop_outer_syntax() {
    let units: Vec<_> = format!("<div>{}</div>", "&".repeat(4096))
        .encode_utf16()
        .collect();
    let text = Text::from_lines(&[&units]).unwrap();
    let state = state(&text, markdown_utf16_extension());
    let stock = syntax(&state);
    let Err(error) = stock.html_overlays() else {
        panic!("expected bounded HTML work");
    };
    assert!(matches!(error, ParseError::LimitExceeded { .. }));
    assert!(std::ptr::eq(error, stock.html_overlays().unwrap_err()));
    assert_eq!(stock.root().range(), 0..units.len());
    assert_eq!(state.text(), &text);
}
