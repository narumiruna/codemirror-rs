use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    language::{
        json::{
            JsonUnitFold, JsonUnitIndent, UNIT_FOLD, UNIT_INDENT, json_syntax_utf16,
            select_json_parent_syntax_utf16,
        },
        lezer::{LANGUAGE_DATA, LanguageFacet, SyntaxTree},
    },
    language_data::json_language,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Precedence, StateConfig,
        Text, TextInput, TransactionChanges, TransactionSpec,
        close_brackets::{CloseBracketData, close_brackets, insert_bracket},
        language::{
            INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, fold_service, foldable,
            get_indentation,
        },
    },
};
use serde_json::{Value, json};

fn read_text(lists: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lists.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn rows(tree: &SyntaxTree) -> Value {
    let mut pending = vec![tree.root()];
    let mut rows = Vec::new();
    while let Some(node) = pending.pop() {
        let range = node.range();
        rows.push(json!([node.name(), range.start, range.end]));
        pending.extend(node.children().rev());
    }
    json!(rows)
}

#[test]
fn lossless_json_attachment_tracks_the_active_language_and_editor_services() {
    let slot = Compartment::new();
    let stock = json_language();
    let alternate_facet =
        LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
    let alternate = stock
        .configure(None, Some("alternate JSON"))
        .with_node_props(&[
            LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(alternate_facet.clone())))
        ]);
    let strict = stock.configure(Some(true), Some("strict JSON"));
    let object: JsonUnitFold = Arc::new(|node, state| {
        let range = node.fold_inside()?;
        assert_eq!(node.node_type().name(), "Object");
        assert_eq!(node.children().next()?.node_type().name(), "{");
        let high = state.text().iter_units(6..7).ok()?.next()? == 0xd83d;
        Some(range.start..range.end - usize::from(high))
    });
    let indent: JsonUnitIndent = Arc::new(|cx| {
        assert_eq!(cx.node().node_type().name(), "Object");
        Some(cx.continue_indentation()? + cx.base_indent()? + cx.position() % 3)
    });
    let folding = stock
        .configure(None, Some("configured JSON"))
        .with_node_props(&[
            UNIT_FOLD.add(move |row| match row.name() {
                "Object" => Some(Some(object.clone())),
                "Array" => Some(None),
                _ => None,
            }),
            UNIT_INDENT.add(move |row| match row.name() {
                "Object" => Some(Some(indent.clone())),
                "Array" => Some(None),
                _ => None,
            }),
        ]);
    let fallback =
        fold_service(|_, line| (line.start == 4).then_some(line.start + 4..line.end + 3));
    let preferred =
        fold_service(|_, line| (line.start == 4).then_some(line.start + 3..line.end + 2))
            .with_precedence(Precedence::High);
    let mut states = include_str!("fixtures/json_utf16_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .peekable();
    let text = read_text(&states.peek().unwrap()["text"]);
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_tab_size(NonZeroUsize::new(4).unwrap())
                .into(),
            INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
            close_brackets(),
            slot.of(stock.utf16_extension()),
            stock.utf16_data(LanguageData::default().with("probe", "stock entry")),
        ]),
    )
    .unwrap();
    for row in states {
        let name = row["name"].as_str().unwrap();
        let before = json_syntax_utf16(&state).unwrap();
        let last = state.text().len();
        let deleted_close = [ChangeSpec {
            range: last - 1..last,
            insert: TextInput::Units(&[]),
        }];
        let removal = TransactionChanges::Specs(&deleted_close);
        let apply = |config: Option<Extension>,
                     changes: Option<TransactionChanges<'_>>,
                     head: Option<usize>| {
            let effects = config
                .into_iter()
                .map(|extension| slot.reconfigure(extension))
                .collect::<Vec<_>>();
            let selection = head.map(|head| EditorSelection::single(head, head));
            state
                .resolve_transaction(&[TransactionSpec {
                    changes,
                    effects: &effects,
                    selection: selection.as_ref(),
                    ..TransactionSpec::default()
                }])
                .and_then(|plan| plan.apply(&state))
        };
        let next = match name {
            "create" => state.clone(),
            "selection" => apply(None, None, Some(6)).unwrap().state,
            "configured folds" => {
                apply(Some(folding.utf16_extension()), None, None)
                    .unwrap()
                    .state
            }
            "fold service precedence" => {
                apply(
                    Some(Extension::group([
                        folding.utf16_extension(),
                        fallback.clone(),
                        preferred.clone(),
                    ])),
                    None,
                    None,
                )
                .unwrap()
                .state
            }
            "stock folds restored" => {
                apply(Some(stock.utf16_extension()), None, None)
                    .unwrap()
                    .state
            }
            "split pair" => {
                apply(
                    None,
                    Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: 7..8,
                        insert: TextInput::Units(&[0x78]),
                    }])),
                    None,
                )
                .unwrap()
                .state
            }
            "alternate" => {
                apply(
                    Some(Extension::group([
                        alternate.utf16_extension(),
                        stock.utf16_extension(),
                    ])),
                    None,
                    None,
                )
                .unwrap()
                .state
            }
            "same handle" => {
                apply(
                    Some(Extension::group([
                        alternate.utf16_extension(),
                        alternate.utf16_extension(),
                    ])),
                    None,
                    None,
                )
                .unwrap()
                .state
            }
            "strict repair" => {
                apply(
                    Some(strict.utf16_extension()),
                    Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: 0..last,
                        insert: TextInput::Text(&read_text(&row["text"])),
                    }])),
                    None,
                )
                .unwrap()
                .state
            }
            "strict rejects" => {
                let Err(EditError::Configuration(ConfigurationError::StrictSyntax(error))) =
                    apply(None, Some(removal), None)
                else {
                    panic!("strict JSON accepted an unfinished object");
                };
                error.map_offset(|offset| {
                    assert_eq!(json!(offset), row["offset"]);
                    offset
                });
                continue;
            }
            "unfinished" => {
                apply(Some(stock.utf16_extension()), Some(removal), None)
                    .unwrap()
                    .state
            }
            "detach" => apply(Some(Extension::default()), None, None).unwrap().state,
            _ => panic!("unknown step {name}"),
        };
        let current = json_syntax_utf16(&next).unwrap();
        assert_eq!(next.text(), &read_text(&row["text"]), "{name}");
        assert_eq!(
            json!(current.as_ref().map(|syntax| syntax.language().name())),
            row["active"],
            "{name}"
        );
        let same = match (&before, &current) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        assert_eq!(json!(same), row["same"], "{name}");
        if let Some(syntax) = current.as_ref() {
            assert_eq!(rows(syntax.tree()), row["treeRows"], "{name}");
            let clip = row["clip"].as_u64().unwrap() as usize;
            let spans = syntax
                .highlights(clip..next.text().len())
                .unwrap()
                .map(|span| {
                    json!([
                        span.range.start,
                        span.range.end,
                        span.tags.iter().map(|tag| tag.name()).collect::<Vec<_>>()
                    ])
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(spans), row["highlights"], "{name} highlight spans");
        }
        let folds = (1..=next.text().line_count())
            .map(|i| {
                let line = next.text().line(i).unwrap().range;
                foldable(&next, line).map(|r| [r.start, r.end])
            })
            .collect::<Vec<_>>();
        assert_eq!(json!(folds), row["folds"], "{name}");
        let plain = IndentContext::new(&next, IndentOptions::default()).unwrap();
        let simulated = IndentContext::new(
            &next,
            IndentOptions {
                simulate_break: Some(7),
                simulate_double_break: true,
                override_indentation: Some(&|start| (start == 0).then_some(6)),
            },
        )
        .unwrap();
        for at in 0..=next.text().len() {
            let indent = [&plain, &simulated].map(|cx| get_indentation(cx, at).unwrap());
            assert_eq!(
                json!(indent),
                row["indentation"][at],
                "{name} indentation at {at}"
            );
            let caret = next
                .update_specs(&[], Some(EditorSelection::single(at, at)))
                .unwrap()
                .state;
            let quote = insert_bracket(&caret, &[0x22]).unwrap().map(|tr| {
                json!([
                    serde_json::from_str::<Value>(&tr.changes.to_json()).unwrap(),
                    tr.selection.unwrap().main().head()
                ])
            });
            assert_eq!(json!(quote), row["quotes"][at], "{name} quotes at {at}");
            let parent = select_json_parent_syntax_utf16(&caret)
                .unwrap()
                .map(|plan| {
                    assert!(plan.changes.is_empty());
                    let selection = plan.selection.unwrap();
                    let range = selection.main();
                    json!([
                        range.anchor(),
                        range.head(),
                        range.undirectional(),
                        plan.scroll_into_view
                    ])
                });
            assert_eq!(json!(parent), row["parents"][at], "{name} parent at {at}");
        }
        let pos = 6.min(next.text().len());
        let data = next
            .language_data_at::<CloseBracketData>("closeBrackets", pos, Assoc::Before)
            .unwrap()
            .into_iter()
            .map(|d| d.brackets)
            .collect::<Vec<_>>();
        assert_eq!(json!(data), row["data"][0], "{name} brackets");
        let probes = ["}", "\u{00a0}]", "\u{0085}]", " ]\n", "😀]"]
            .map(|text| text.encode_utf16().collect::<Vec<_>>());
        let input = next
            .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", pos, Assoc::Before)
            .unwrap()
            .into_iter()
            .map(|test| probes.each_ref().map(|text| test(text)))
            .collect::<Vec<_>>();
        assert_eq!(json!(input), row["data"][1], "{name} indentOnInput");
        let probes = next
            .language_data_at::<&str>("probe", pos, Assoc::Before)
            .unwrap();
        assert_eq!(json!(probes), row["data"][2], "{name} metadata");
        state = next;
    }
}
