use codemirror_rs::{
    Assoc, Text, Transaction,
    language::{
        markdown::{
            MarkdownConfig, MarkdownDocument, MarkdownNodeKind, MarkdownSyntaxSource,
            MarkdownUnitNode, MarkdownUnitSyntax, commonmark_utf16_extension,
            markdown_syntax_utf16, markdown_utf16_extension, markdown_utf16_with_config,
            select_markdown_parent_syntax_utf16,
        },
        utf16::{IndentContext, IndentOptions, foldable, get_indentation},
    },
    language_data::json_language,
    utf16::{self, commands::CommentTokens},
};
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/markdown_unit_syntax.jsonl");

fn capture() -> impl Iterator<Item = Value> {
    REPLAY
        .lines()
        .skip(1)
        .map(|row| serde_json::from_str(row).unwrap())
}

fn snapshot(node: MarkdownUnitNode<'_>, depth: usize, nodes: &mut Vec<Value>) {
    let range = node.range();
    nodes.push(json!([depth, node.kind().name(), range.start, range.end]));
    for child in node.children() {
        snapshot(child, depth + 1, nodes);
    }
}

fn stored(lines: &[Vec<u16>]) -> utf16::Text {
    utf16::Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn pinned_markdown_unit_syntax() {
    for row in capture() {
        let name = &row["name"];
        let source = if row["raw"].is_array() {
            MarkdownSyntaxSource::Raw(serde_json::from_value(row["raw"].clone()).unwrap())
        } else {
            let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
            MarkdownSyntaxSource::Stored(stored(&lines))
        };
        let doc = MarkdownUnitSyntax::parse(source).unwrap_or_else(|| panic!("rejected {name}"));
        let units = match doc.source() {
            MarkdownSyntaxSource::Raw(units) => {
                assert_eq!(json!(units), row["raw"], "{name}");
                units.clone()
            }
            MarkdownSyntaxSource::Stored(text) => {
                assert_eq!(json!(text.to_lines()), row["lines"], "{name}");
                text.to_units()
            }
        };
        assert_eq!(doc.root().range(), 0..units.len(), "{name}");
        let mut actual = Vec::new();
        snapshot(doc.root(), 0, &mut actual);
        assert_eq!(json!(actual), row["nodes"], "{name}");
        for query in row["highlights"].as_array().unwrap() {
            let [from, through]: [usize; 2] = serde_json::from_value(query[0].clone()).unwrap();
            let mut got: Vec<(usize, usize, String)> = Vec::new();
            for item in doc.highlights(from..through).unwrap() {
                let paint = item
                    .tags
                    .iter()
                    .map(|tag| tag.name())
                    .collect::<Vec<_>>()
                    .join(" ");
                if let Some(last) = got
                    .last_mut()
                    .filter(|last| last.1 == item.range.start && last.2 == paint)
                {
                    last.1 = item.range.end;
                } else {
                    got.push((item.range.start, item.range.end, paint));
                }
            }
            assert_eq!(json!(got), query[1], "{name}: highlights {from}..{through}");
        }
        assert!(doc.highlights(0..units.len() + 1).is_none());
        let lengths: Vec<_> = match doc.source() {
            MarkdownSyntaxSource::Raw(units) => {
                units.split(|&unit| unit == 10).map(<[u16]>::len).collect()
            }
            MarkdownSyntaxSource::Stored(text) => (1..=text.line_count())
                .map(|n| text.line(n).unwrap().range.len())
                .collect(),
        };
        let mut start = 0;
        let folds: Vec<_> = lengths
            .into_iter()
            .map(|len| {
                let end = start + len;
                let result = doc.foldable(start..end).map(|fold| [fold.start, fold.end]);
                start = end + 1;
                result
            })
            .collect();
        assert_eq!(json!(folds), row["folds"], "{name} folds");
        // Check both directions, including CRLF, surrogate halves, and EOF.
        let mut byte = 0;
        for (at, &unit) in units.iter().enumerate() {
            assert_eq!(doc.shadow_byte_at(at), Some(byte), "{name}");
            assert_eq!(doc.unit_at_shadow_byte(byte), Some(at), "{name}");
            let end = byte
                + char::from_u32(u32::from(unit))
                    .unwrap_or('\u{e000}')
                    .len_utf8();
            for interior in byte + 1..end {
                assert_eq!(doc.unit_at_shadow_byte(interior), None, "{name}");
            }
            byte = end;
        }
        assert_eq!(doc.shadow_byte_at(units.len()), Some(byte), "{name}");
        assert_eq!(doc.unit_at_shadow_byte(byte), Some(units.len()), "{name}");
        assert_eq!(doc.shadow_byte_at(units.len() + 1), None, "{name}");
        assert_eq!(doc.unit_at_shadow_byte(byte + 1), None, "{name}");
    }
}

#[test]
fn quote_list_start_correction_leaves_the_byte_parser_unchanged() {
    for row in capture().filter(|row| {
        matches!(
            row["name"].as_str(),
            Some("raw CR before a quoted list" | "literal LF before a quoted list")
        )
    }) {
        let (source, native_line) = if row["raw"].is_array() {
            let raw: Vec<u16> = serde_json::from_value(row["raw"].clone()).unwrap();
            let line = String::from_utf16(&raw).unwrap();
            (MarkdownSyntaxSource::Raw(raw), line)
        } else {
            let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
            assert_eq!(lines.len(), 1);
            (
                MarkdownSyntaxSource::Stored(stored(&lines)),
                String::from_utf16(&lines[0]).unwrap(),
            )
        };
        assert!(MarkdownUnitSyntax::parse(source).is_some());
        // ASCII makes native byte ranges and exact unit ranges identical.
        let native = MarkdownDocument::parse(Text::from_lines(&[&native_line]));
        let list = native
            .nodes()
            .find(|node| node.kind() == MarkdownNodeKind::BulletList)
            .unwrap();
        let lezer_list = row["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node[1] == "BulletList")
            .unwrap();
        assert_eq!(list.range(), 2..5);
        assert_eq!(*lezer_list, json!([2, "BulletList", 1, 5]));
    }
}

#[test]
fn rejects_inline_depth_outside_the_slice() {
    let deep = format!("{}x{}", "*".repeat(96), "*".repeat(96));
    let source = MarkdownSyntaxSource::Raw(deep.encode_utf16().collect());
    assert!(MarkdownUnitSyntax::parse(source).is_none());
}

fn editor_text(row: &Value) -> utf16::Text {
    if row["raw"].is_array() {
        let units: Vec<u16> = serde_json::from_value(row["raw"].clone()).unwrap();
        utf16::Text::from_lines(&units.split(|&unit| unit == 10).collect::<Vec<_>>()).unwrap()
    } else {
        stored(&serde_json::from_value::<Vec<Vec<u16>>>(row["lines"].clone()).unwrap())
    }
}

#[test]
fn attached_commonmark_uses_stored_lines_and_separates_heading_support() {
    for row in capture() {
        let name = &row["name"];
        let text = editor_text(&row);
        for (extension, folds_key, indents_key) in [
            (commonmark_utf16_extension(), "bareFolds", "bareIndents"),
            (markdown_utf16_extension(), "folds", "indents"),
        ] {
            let state = utf16::EditorState::new_with_extensions(
                utf16::TextInput::Text(&text),
                utf16::EditorSelection::single(0, 0),
                extension,
            )
            .unwrap();
            let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
            assert!(matches!(syntax.source(), MarkdownSyntaxSource::Stored(doc) if doc == &text));
            let mut nodes = Vec::new();
            snapshot(syntax.root(), 0, &mut nodes);
            assert_eq!(json!(nodes), row["nodes"], "{name}");
            let context = IndentContext::new(&state, IndentOptions::default()).unwrap();
            let (folds, indents): (Vec<_>, Vec<_>) = (1..=text.line_count())
                .map(|n| {
                    let line = text.line(n).unwrap().range;
                    let indent = get_indentation(&context, line.start).unwrap();
                    (
                        foldable(&state, line).map(|span| [span.start, span.end]),
                        indent,
                    )
                })
                .unzip();
            assert_eq!(json!(folds), row[folds_key], "{name}: {folds_key}");
            assert_eq!(json!(indents), row[indents_key], "{name}: {indents_key}");
            let comments: Vec<_> = state
                .language_data_at::<CommentTokens>("commentTokens", text.len(), Assoc::Before)
                .unwrap()
                .into_iter()
                .map(|comment| {
                    assert!(comment.line.is_none());
                    let (open, close) = comment.block.unwrap();
                    json!({"block": {"open": String::from_utf16(&open).unwrap(), "close": String::from_utf16(&close).unwrap()}})
                })
                .collect();
            assert_eq!(json!(comments), row["comments"], "{name}");
        }
    }
}

#[test]
fn attached_commonmark_expands_exact_unit_selections_without_parsing() {
    for row in capture() {
        let text = editor_text(&row);
        for probe in row["parents"].as_array().unwrap() {
            let selection =
                utf16::EditorSelection::from_json(&probe["selection"].to_string()).unwrap();
            let mut state = utf16::EditorState::new_with_extensions(
                utf16::TextInput::Text(&text),
                selection,
                utf16::Extension::group([
                    commonmark_utf16_extension(),
                    json_language().utf16_extension(),
                    utf16::StateConfig::new(&[], true).into(),
                ]),
            )
            .unwrap();
            let before = markdown_syntax_utf16(&state).unwrap().unwrap();
            for expected in probe["steps"].as_array().unwrap() {
                let actual = select_markdown_parent_syntax_utf16(&state).unwrap().map_or(Value::Null, |plan| {
                    let selection = plan.selection.as_ref().unwrap();
                    assert!(plan.changes.is_empty());
                    let result = json!({
                        "selection": serde_json::from_str::<Value>(&selection.to_json()).unwrap(),
                        "directions": selection.ranges().iter().map(|r| r.undirectional()).collect::<Vec<_>>(),
                        "event": plan.annotation(Transaction::user_event_annotation()),
                        "scroll": plan.scroll_into_view,
                    });
                    state = plan.apply(&state).unwrap().state;
                    assert_eq!(state.text(), &text);
                    assert!(std::sync::Arc::ptr_eq(&before, &markdown_syntax_utf16(&state).unwrap().unwrap()));
                    result
                });
                assert_eq!(
                    &actual, expected,
                    "{} from {}",
                    row["name"], probe["selection"]
                );
            }
        }
    }
}

#[test]
fn basic_setup_routes_parent_selection_to_lossless_markdown() {
    use std::time::Duration;
    use utf16::{
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        setup::basic_setup,
        view::{
            EditorView,
            keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        },
    };

    let row = capture()
        .find(|row| row["name"] == "UTF-16 units in ATX, Setext and thematic break")
        .unwrap();
    let probe = &row["parents"][0];
    let selection = utf16::EditorSelection::from_json(&probe["selection"].to_string()).unwrap();
    let text = editor_text(&row);
    let state = utf16::EditorState::new_with_extensions(
        utf16::TextInput::Text(&text),
        selection,
        utf16::Extension::group([markdown_utf16_extension(), basic_setup()]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    for expected in probe["steps"].as_array().unwrap() {
        let result = keys
            .dispatch(
                &mut view,
                "editor",
                KeyEvent::new(
                    "i",
                    KeyModifiers {
                        control: true,
                        ..KeyModifiers::default()
                    },
                ),
                Duration::ZERO,
                CommandGeometry::default(),
            )
            .unwrap();
        assert_eq!(result.update.is_none(), expected.is_null());
        if let Some(update) = result.update {
            assert_eq!(
                serde_json::from_str::<Value>(&update.state().selection().to_json()).unwrap(),
                expected["selection"]
            );
            assert_eq!(update.state().text(), &text);
        }
    }
}

#[test]
fn attachment_updates_only_the_winner_and_keeps_the_previous_snapshot() {
    use std::sync::Arc;
    use utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, TextInput,
        TransactionChanges, TransactionSpec,
    };

    let slot = Compartment::new();
    let source = utf16::Text::from_lines(&[&[b'#'.into(), 32, 0xd83d, 0xde00], &[0xdc00]]).unwrap();
    let start = EditorState::new_with_extensions(
        TextInput::Text(&source),
        EditorSelection::single(0, 0),
        slot.of(markdown_utf16_extension()),
    )
    .unwrap();
    let initial = markdown_syntax_utf16(&start).unwrap().unwrap();
    let selected = start
        .prepare_transaction(&[TransactionSpec {
            selection: Some(&EditorSelection::single(3, 3)),
            effects: &[slot.reconfigure(markdown_utf16_with_config(MarkdownConfig {
                add_keymap: false,
                complete_html_tags: false,
                paste_url_as_link: false,
            }))],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    let kept = markdown_syntax_utf16(&selected).unwrap().unwrap();
    assert!(Arc::ptr_eq(&initial, &kept));
    assert_eq!(foldable(&selected, 0..4), Some(4..6));

    let edits = ChangeSet::of(source.len(), [Change::new(3..4, utf16::Text::default())]).unwrap();
    let edited = selected
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&edits)),
            effects: &[slot.reconfigure(commonmark_utf16_extension())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    let syntax = markdown_syntax_utf16(&edited).unwrap().unwrap();
    assert!(!Arc::ptr_eq(&initial, &syntax));
    assert!(matches!(initial.source(), MarkdownSyntaxSource::Stored(doc) if doc == &source));
    assert_eq!(
        edited.text().to_lines(),
        vec![vec![35, 32, 0xd83d], vec![0xdc00]]
    );
    assert_eq!(foldable(&edited, 0..3), None);

    let use_json = slot.reconfigure(Extension::group([
        json_language().utf16_extension(),
        markdown_utf16_extension(),
    ]));
    let json_state = edited
        .prepare_transaction(&[TransactionSpec {
            effects: &[use_json],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(markdown_syntax_utf16(&json_state).unwrap().is_none());
    let resumed = json_state
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(markdown_utf16_extension())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    let current = markdown_syntax_utf16(&resumed).unwrap().unwrap();
    assert!(matches!(current.source(), MarkdownSyntaxSource::Stored(doc) if doc == edited.text()));
    assert_eq!(foldable(&resumed, 0..3), Some(3..5));

    let deep: Vec<_> = format!("{}x{}", "*".repeat(96), "*".repeat(96))
        .encode_utf16()
        .collect();
    let deeper = utf16::Text::from_lines(&[&deep]).unwrap();
    let edit = ChangeSet::of(
        resumed.text().len(),
        [Change::new(0..resumed.text().len(), deeper.clone())],
    )
    .unwrap();
    let unsupported = resumed
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&edit)),
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(unsupported.text(), &deeper);
    assert!(markdown_syntax_utf16(&unsupported).unwrap().is_none());
    assert!(Arc::ptr_eq(
        &current,
        &markdown_syntax_utf16(&resumed).unwrap().unwrap()
    ));
}
