use std::sync::Arc;

use codemirror_rs::{
    Assoc, Precedence, Transaction,
    autocomplete::utf16::completion_sources_at,
    language::{
        TagModifier,
        markdown::{
            MarkdownDialect, MarkdownSyntaxSource, MarkdownUnitNode, MarkdownUnitSyntax,
            commonmark_utf16_extension, delete_markup_backward_utf16,
            extended_markdown_utf16_extension, insert_newline_continue_markup_utf16,
            markdown_completion_source_utf16, markdown_syntax_utf16, paste_url_as_link_utf16,
        },
        utf16::{IndentContext, IndentOptions, foldable, get_indentation},
    },
    language_data::json_language,
    utf16::{self, commands::CommentTokens, view::keymap::keymap_inputs},
    view::utf16::{ClipboardLinewiseMemory, plan_clipboard_paste},
};
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/markdown_unit_extended.jsonl");

fn capture() -> impl Iterator<Item = Value> {
    REPLAY
        .lines()
        .skip(1)
        .map(|row| serde_json::from_str(row).unwrap())
}

#[test]
fn replay_uses_the_repository_pins() {
    let header: Value = serde_json::from_str(REPLAY.lines().next().unwrap()).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in ["@codemirror/lang-markdown", "@lezer/markdown"] {
        assert!(packages.iter().any(|package| package["name"] == name));
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|key| manifest[key].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        assert_eq!(package["version"], pin["version"]);
        assert_eq!(package["integrity"], pin["integrity"]);
    }
}

fn snapshot(node: MarkdownUnitNode<'_>) -> Value {
    fn visit(node: MarkdownUnitNode<'_>, depth: usize, nodes: &mut Vec<Value>) {
        let range = node.range();
        nodes.push(json!([depth, node.kind().name(), range.start, range.end]));
        for child in node.children() {
            visit(child, depth + 1, nodes);
        }
    }
    let mut nodes = Vec::new();
    visit(node, 0, &mut nodes);
    json!(nodes)
}

fn stored(lines: &[Vec<u16>]) -> utf16::Text {
    utf16::Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(doc: &utf16::Text, selection: utf16::EditorSelection) -> utf16::EditorState {
    utf16::EditorState::new_with_extensions(
        utf16::TextInput::Text(doc),
        selection,
        extended_markdown_utf16_extension(),
    )
    .unwrap()
}

fn input(row: &Value) -> (MarkdownSyntaxSource, utf16::Text) {
    if row["raw"].is_array() {
        let units: Vec<u16> = serde_json::from_value(row["raw"].clone()).unwrap();
        let doc = utf16::Text::from_lines(&units.split(|&u| u == 10).collect::<Vec<_>>()).unwrap();
        (MarkdownSyntaxSource::Raw(units), doc)
    } else {
        let doc = stored(&serde_json::from_value::<Vec<Vec<u16>>>(row["lines"].clone()).unwrap());
        (MarkdownSyntaxSource::Stored(doc.clone()), doc)
    }
}

fn plan_result(state: &utf16::EditorState, plan: Option<utf16::TransactionPlan>) -> Value {
    plan.map_or(Value::Null, |plan| {
        let event = plan.annotation(Transaction::user_event_annotation()).cloned();
        let scroll = plan.scroll_into_view;
        let applied = plan.apply(state).unwrap().state;
        json!({"lines": applied.text().to_lines(), "head": applied.selection().main().head(), "event": event, "scroll": scroll})
    })
}

#[test]
fn pinned_extended_trees_and_parser_services() {
    let mut discrepancies = Vec::new();
    for row in capture() {
        let name = row["name"].as_str().unwrap();
        let (source, doc) = input(&row);
        let syntax = MarkdownUnitSyntax::parse_with_dialect(source, MarkdownDialect::Extended)
            .unwrap_or_else(|| panic!("rejected {name}"));
        assert_eq!(syntax.dialect(), MarkdownDialect::Extended);
        let mut check = |key: &str, actual: Value, expected: &Value| {
            if actual != *expected {
                discrepancies.push(format!("{name} {key}:\ngot {actual}\nexpected {expected}"));
            }
        };
        check("tree", snapshot(syntax.root()), &row["nodes"]);
        let units = doc.to_units();
        match syntax.source() {
            MarkdownSyntaxSource::Raw(raw) => assert_eq!(json!(raw), row["raw"], "{name}"),
            MarkdownSyntaxSource::Stored(text) => {
                assert_eq!(json!(text.to_lines()), row["lines"], "{name}")
            }
        }
        let mut byte = 0;
        for (at, &unit) in units.iter().enumerate() {
            assert_eq!(syntax.shadow_byte_at(at), Some(byte), "{name}");
            assert_eq!(syntax.unit_at_shadow_byte(byte), Some(at), "{name}");
            let end = byte
                + char::from_u32(u32::from(unit))
                    .unwrap_or('\u{e000}')
                    .len_utf8();
            for interior in byte + 1..end {
                assert_eq!(syntax.unit_at_shadow_byte(interior), None, "{name}");
            }
            byte = end;
        }
        assert_eq!(syntax.shadow_byte_at(units.len()), Some(byte), "{name}");
        assert_eq!(
            syntax.unit_at_shadow_byte(byte),
            Some(units.len()),
            "{name}"
        );
        assert_eq!(syntax.shadow_byte_at(units.len() + 1), None, "{name}");
        assert_eq!(syntax.unit_at_shadow_byte(byte + 1), None, "{name}");

        for query in row["highlights"].as_array().unwrap() {
            let [from, to]: [usize; 2] = serde_json::from_value(query[0].clone()).unwrap();
            let mut spans: Vec<(usize, usize, String)> = Vec::new();
            for item in syntax.highlights(from..to).unwrap() {
                let paint = item
                    .tags
                    .iter()
                    .map(|tag| match tag.modifiers() {
                        [] => tag.name().to_owned(),
                        [TagModifier::Special] => format!("special({})", tag.name()),
                        other => panic!("unexpected tag modifiers: {other:?}"),
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                if let Some(last) = spans
                    .last_mut()
                    .filter(|last| last.1 == item.range.start && last.2 == paint)
                {
                    last.1 = item.range.end;
                } else {
                    spans.push((item.range.start, item.range.end, paint));
                }
            }
            check(&format!("highlights {from}..{to}"), json!(spans), &query[1]);
        }

        let editor = state(&doc, utf16::EditorSelection::single(0, 0));
        assert!(keymap_inputs(&editor).unwrap().is_empty(), "{name}");
        assert!(
            completion_sources_at(&editor, doc.len())
                .unwrap()
                .is_empty(),
            "{name}"
        );
        let attached = markdown_syntax_utf16(&editor).unwrap().unwrap();
        assert!(matches!(attached.source(), MarkdownSyntaxSource::Stored(text) if text == &doc));
        check("attached tree", snapshot(attached.root()), &row["nodes"]);
        let indent_context = IndentContext::new(&editor, IndentOptions::default()).unwrap();
        let (folds, indents): (Vec<_>, Vec<_>) = (1..=doc.line_count())
            .map(|n| {
                let line = doc.line(n).unwrap().range;
                let indent = get_indentation(&indent_context, line.start).unwrap();
                (
                    foldable(&editor, line).map(|span| [span.start, span.end]),
                    indent,
                )
            })
            .unzip();
        check("block folds", json!(folds), &row["folds"]);
        check("indentation", json!(indents), &row["indents"]);
        let comments: Vec<_> = editor.language_data_at::<CommentTokens>("commentTokens", doc.len(), Assoc::Before)
            .unwrap().into_iter().map(|comment| {
                assert!(comment.line.is_none());
                let (open, close) = comment.block.unwrap();
                json!({"block": {"open": String::from_utf16(&open).unwrap(), "close": String::from_utf16(&close).unwrap()}})
            }).collect();
        check("metadata", json!(comments), &row["comments"]);
        for probe in row["markup"].as_array().unwrap() {
            let head = probe["head"].as_u64().unwrap() as usize;
            let state = state(&doc, utf16::EditorSelection::single(head, head));
            let previous = markdown_syntax_utf16(&state).unwrap().unwrap();
            let plan = match probe["key"].as_str().unwrap() {
                "Enter" => insert_newline_continue_markup_utf16(&state),
                "Backspace" => delete_markup_backward_utf16(&state),
                _ => unreachable!(),
            }
            .unwrap();
            assert!(Arc::ptr_eq(
                &previous,
                &markdown_syntax_utf16(&state).unwrap().unwrap()
            ));
            check(
                probe["key"].as_str().unwrap(),
                plan_result(&state, plan),
                &probe["result"],
            );
        }
        for probe in row["completion"].as_array().unwrap() {
            let pos = serde_json::from_value(probe["pos"].clone()).unwrap();
            assert!(completion_sources_at(&editor, pos).unwrap().is_empty());
            let result = markdown_completion_source_utf16()(&editor, pos, false).unwrap();
            let actual = result.map_or(Value::Null, |result| {
                let first: Vec<_> = result.options.iter().take(3).map(|option| {
                    [String::from_utf16(&option.label).unwrap(),
                        String::from_utf16(option.kind.as_ref().unwrap()).unwrap()]
                }).collect();
                json!({"from": result.from, "to": result.to, "count": result.options.len(), "first": first})
            });
            check("explicit prose completion", actual, &probe["result"]);
        }
        for probe in row["paste"].as_array().unwrap() {
            let anchor = serde_json::from_value(probe["anchor"].clone()).unwrap();
            let head = serde_json::from_value(probe["head"].clone()).unwrap();
            let selection = utf16::EditorSelection::single(anchor, head);
            let editor = state(&doc, selection.clone());
            let without_parser = utf16::EditorState::new_with_extensions(
                utf16::TextInput::Text(&doc),
                selection,
                utf16::Extension::group([]),
            )
            .unwrap();
            let clipboard: Vec<u16> = serde_json::from_value(probe["clipboard"].clone()).unwrap();
            let normal_paste = |state| {
                plan_clipboard_paste(state, &clipboard, &ClipboardLinewiseMemory::default())
                    .unwrap()
            };
            let expected_fallback = plan_result(&without_parser, normal_paste(&without_parser));
            assert_eq!(
                plan_result(&editor, normal_paste(&editor)),
                expected_fallback,
                "{name}"
            );
            let syntax = markdown_syntax_utf16(&editor).unwrap().unwrap();
            let plan = paste_url_as_link_utf16(&syntax, &editor, &clipboard).unwrap();
            check(
                "explicit URL paste",
                plan_result(&editor, plan),
                &probe["result"],
            );
        }
    }
    assert!(discrepancies.is_empty(), "{}", discrepancies.join("\n"));
}

#[test]
fn shared_language_winner_reparses_only_when_needed() {
    use utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
    };

    let slot = Compartment::new();
    let row = capture()
        .find(|row| row["name"] == "tasks and explicit markup commands at pair interior")
        .unwrap();
    let (_, doc) = input(&row);
    let start = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(commonmark_utf16_extension()),
            extended_markdown_utf16_extension(),
        ]),
    )
    .unwrap();
    let common = markdown_syntax_utf16(&start).unwrap().unwrap();
    assert_eq!(common.dialect(), MarkdownDialect::CommonMark);

    let configure = |state: &EditorState, extension| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let extended = configure(&start, extended_markdown_utf16_extension());
    let original = markdown_syntax_utf16(&extended).unwrap().unwrap();
    assert_eq!(original.dialect(), MarkdownDialect::Extended);
    assert_eq!(snapshot(original.root()), row["nodes"]);
    assert_eq!(
        extended
            .language_data_at::<CommentTokens>("commentTokens", 7, Assoc::Before)
            .unwrap()
            .len(),
        1
    );

    let selected = extended
        .prepare_transaction(&[TransactionSpec {
            selection: Some(&EditorSelection::single(7, 7)),
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &original,
        &markdown_syntax_utf16(&selected).unwrap().unwrap()
    ));

    let json = configure(
        &selected,
        json_language()
            .utf16_extension()
            .with_precedence(Precedence::High),
    );
    assert!(markdown_syntax_utf16(&json).unwrap().is_none());
    assert!(
        json.language_data_at::<CommentTokens>("commentTokens", 7, Assoc::Before)
            .unwrap()
            .is_empty()
    );
    let resumed = configure(
        &json,
        commonmark_utf16_extension().with_precedence(Precedence::Low),
    );
    assert_eq!(
        markdown_syntax_utf16(&resumed).unwrap().unwrap().dialect(),
        MarkdownDialect::Extended
    );

    let edit = ChangeSet::of(doc.len(), [Change::new(7..8, Text::default())]).unwrap();
    let edited = resumed
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&edit)),
            effects: &[slot.reconfigure(commonmark_utf16_extension())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    let latest = markdown_syntax_utf16(&edited).unwrap().unwrap();
    assert_eq!(latest.dialect(), MarkdownDialect::CommonMark);
    assert_eq!(&edited.text().to_lines()[0][6..9], &[0xd83d, 32, 126]);
    assert!(matches!(latest.source(), MarkdownSyntaxSource::Stored(text) if text == edited.text()));
    assert!(matches!(original.source(), MarkdownSyntaxSource::Stored(text) if text == &doc));
    assert!(Arc::ptr_eq(
        &common,
        &markdown_syntax_utf16(&start).unwrap().unwrap()
    ));
}

#[test]
fn extended_slice_decline_does_not_reject_the_edit() {
    use utf16::{Change, ChangeSet, EditorSelection, Text, TransactionChanges, TransactionSpec};

    let doc = stored(&["- [x] :ok:".encode_utf16().collect()]);
    let start = state(&doc, EditorSelection::single(0, 0));
    let original = markdown_syntax_utf16(&start).unwrap().unwrap();
    // A task body can hit the native depth limit too, even without emphasis.
    let deep = format!("- [x] {}x{}", "![".repeat(96), "]".repeat(96));
    let deep = stored(&[deep.encode_utf16().collect()]);
    let replace = |state: &utf16::EditorState, text: Text| {
        let edit = ChangeSet::of(
            state.text().len(),
            [Change::new(0..state.text().len(), text)],
        )
        .unwrap();
        state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&edit)),
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let declined = replace(&start, deep.clone());
    assert_eq!(declined.text(), &deep);
    assert!(markdown_syntax_utf16(&declined).unwrap().is_none());
    assert!(Arc::ptr_eq(
        &original,
        &markdown_syntax_utf16(&start).unwrap().unwrap()
    ));
    let restored = replace(&declined, doc);
    assert_eq!(
        snapshot(markdown_syntax_utf16(&restored).unwrap().unwrap().root()),
        snapshot(original.root())
    );
}
