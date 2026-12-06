use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::{
    autocomplete::utf16::CompletionSource, brackets::utf16::insert_bracket,
};
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        css::{css_language, css_syntax_utf16, utf16::css_completion_source},
        html::{HtmlLanguage, HtmlOptions, html_language, html_syntax_utf16},
        javascript::{JavascriptOptions, javascript_language, javascript_syntax_utf16},
        lezer::{
            LANGUAGE_DATA, LanguageFacet, SyntaxTree, cursor_lr_syntax_utf16,
            select_lr_parent_syntax_utf16, unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::NativeLanguage,
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn tree_rows(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn language(row: &Value) -> HtmlLanguage {
    html_language().with_stock_mounts().configure(
        Some(HtmlOptions {
            match_closing_tags: row["options"][0].as_bool().unwrap(),
            self_closing_tags: row["options"][1].as_bool().unwrap(),
        }),
        None,
    )
}

fn state_for(row: &Value, slot: &Compartment) -> EditorState {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(language(row).utf16_extension()),
            StateConfig::default()
                .with_line_separator(&[b'|' as u16])
                .into(),
            html_language().utf16_data(LanguageData::default().with("probe", 'H')),
            css_language().utf16_data(LanguageData::default().with("probe", 'C')),
            javascript_language(JavascriptOptions::default())
                .utf16_data(LanguageData::default().with("probe", 'J')),
        ]),
    )
    .unwrap()
}

fn reconfigure(state: &EditorState, slot: &Compartment, language: &HtmlLanguage) -> EditorState {
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
    plan.effects
        .push(slot.reconfigure(language.utf16_extension()));
    plan.apply(state).unwrap().state
}

fn check(state: &EditorState, row: &Value) {
    let label = &row["label"];
    let syntax = html_syntax_utf16(state).unwrap().unwrap();
    let doc = state.text();
    let css = css_language();
    let js = javascript_language(JavascriptOptions::default());
    assert!(css_syntax_utf16(state).unwrap().is_none());
    assert!(javascript_syntax_utf16(state).unwrap().is_none());
    assert_eq!(syntax.text(), doc);
    assert_eq!(json!(doc.to_lines()), row["lines"], "{label}");
    assert_eq!(
        tree_rows(syntax.tree()),
        tree_rows(&language(row).parse_utf16(&doc.to_units()).unwrap())
    );
    let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
    let mounts = row["mounts"].as_array().unwrap();
    assert_eq!(syntax.mounts().len(), mounts.len(), "{label}");
    let (mut js_regions, mut css_regions) = (Vec::new(), Vec::new());
    for (mount, want) in syntax.mounts().iter().zip(mounts) {
        let range = mount.range();
        assert_eq!(json!(span(range.clone())), want["range"], "{label}");
        assert_eq!(*mount.text(), doc.slice(range.clone()).unwrap());
        assert_eq!(mount.tree().root().range(), 0..range.len());
        let route = want["route"].as_str().unwrap();
        let (root, kind, facet) = match route {
            "Sheet" | "Styles" => {
                css_regions.push(range.clone());
                (
                    if route == "Sheet" {
                        "StyleSheet"
                    } else {
                        "Styles"
                    },
                    NativeLanguage::Css,
                    css.data_facet(),
                )
            }
            _ => {
                js_regions.push(range.clone());
                (
                    if route == "Expression" {
                        "SingleExpression"
                    } else {
                        "Script"
                    },
                    NativeLanguage::Javascript(JavascriptOptions {
                        typescript: matches!(route, "TS" | "TSX"),
                        jsx: matches!(route, "JSX" | "TSX"),
                    }),
                    js.data_facet(),
                )
            }
        };
        assert_eq!(mount.tree().root().name(), root, "{label} at {range:?}");
        assert_eq!(
            mount.tree().root().language_id(),
            Some(kind.highlight_id()),
            "{label}"
        );
        assert!(mount.data_facet() == Some(facet), "{label}");
        if !want["syntax"].is_null() {
            assert_eq!(json!(mount.text().to_lines()), want["lines"], "{label}");
            assert_eq!(
                tree_rows(mount.tree()),
                want["syntax"],
                "{label} at {range:?}"
            );
            if !range.is_empty() {
                assert_eq!(
                    snapshot.highlight_context(range),
                    mount.tree().highlight_context()
                );
            }
        }
    }
    assert_eq!(
        css.find_regions_utf16(state).unwrap(),
        css_regions,
        "{label}"
    );
    for typescript in [false, true] {
        for jsx in [false, true] {
            assert_eq!(
                javascript_language(JavascriptOptions { typescript, jsx })
                    .find_regions_utf16(state)
                    .unwrap(),
                js_regions,
                "{label}"
            );
        }
    }
    let mut data = row["data"].as_str().unwrap().chars();
    let mut neutral = row["neutral"].as_str().unwrap().chars();
    for pos in row["boundary"].as_array().unwrap().iter().map(at) {
        let expected = neutral.next().unwrap();
        let probe = if expected == 'X' { 'J' } else { expected };
        assert_eq!(
            state
                .language_data_at_with_side::<char>("probe", pos, 0.0)
                .unwrap(),
            [probe],
            "{label} neutral {pos}"
        );
        let comments = state
            .language_data_at_with_side::<CommentTokens>("commentTokens", pos, 0.0)
            .unwrap();
        let open = match expected {
            'X' => "{/*",
            'H' => "<!--",
            _ => "/*",
        };
        assert_eq!(
            comments[0].block.as_ref().unwrap().0,
            open.encode_utf16().collect::<Vec<_>>(),
            "{label} neutral comment {pos}"
        );
        for side in [Assoc::Before, Assoc::After] {
            let expected = data.next().unwrap();
            let probe = if expected == 'X' { 'J' } else { expected };
            assert_eq!(
                js.is_active_at_utf16(state, pos, side).unwrap(),
                probe == 'J',
                "{label} {pos} {side:?}"
            );
            assert_eq!(
                css.is_active_at_utf16(state, pos, side).unwrap(),
                probe == 'C',
                "{label} {pos} {side:?}"
            );
            assert_eq!(
                html_language()
                    .is_active_at_utf16(state, pos, side)
                    .unwrap(),
                probe == 'H',
                "{label} {pos} {side:?}"
            );
            assert_eq!(
                state.language_data_at::<char>("probe", pos, side).unwrap(),
                [probe]
            );
            let comments = state
                .language_data_at::<CommentTokens>("commentTokens", pos, side)
                .unwrap();
            let open = match expected {
                'X' => "{/*",
                'H' => "<!--",
                _ => "/*",
            };
            assert_eq!(
                comments[0].block.as_ref().unwrap().0,
                open.encode_utf16().collect::<Vec<_>>(),
                "{label} comment {pos} {side:?}"
            );
            assert!(
                state
                    .language_data_at::<CompletionSource>("autocomplete", pos, side)
                    .unwrap()
                    .is_empty()
            );
        }
    }
    assert!(data.next().is_none());
    assert!(neutral.next().is_none());
    if row["highlights"].is_null() {
        return;
    }
    let mut tags: Vec<(usize, usize, String)> = Vec::new();
    for item in snapshot.highlights(0..doc.len()).unwrap() {
        let names = item
            .tags
            .iter()
            .map(|tag| {
                let mut name = tag.name().to_owned();
                for modifier in tag.modifiers() {
                    name.push_str(&format!(".{modifier:?}").to_ascii_lowercase());
                }
                name
            })
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(last) = tags
            .last_mut()
            .filter(|last| last.1 == item.range.start && last.2 == names)
        {
            last.1 = item.range.end;
        } else {
            tags.push((item.range.start, item.range.end, names));
        }
    }
    assert_eq!(json!(tags), row["highlights"], "{label}: highlights");
    for q in row["folds"].as_array().unwrap() {
        let line = at(&q[0][0])..at(&q[0][1]);
        assert_eq!(
            json!(foldable(state, line).map(span)),
            q[1],
            "{label}: fold {q}"
        );
    }
    let indent = IndentContext::new(state, IndentOptions::default()).unwrap();
    for q in row["indent"].as_array().unwrap() {
        assert_eq!(
            json!(get_indentation(&indent, at(&q[0])).unwrap()),
            q[1],
            "{label}: indent {q}"
        );
    }
    for q in row["brackets"].as_array().unwrap() {
        let side = if q[1] == -1 {
            Assoc::Before
        } else {
            Assoc::After
        };
        let hit = match_brackets(state, at(&q[0]), side, BracketConfig::default()).unwrap();
        assert_eq!(
            json!(hit.map(|hit| (span(hit.start), hit.end.map(span), hit.matched))),
            q[2],
            "{label}: bracket {q}"
        );
    }
    let select = |q: &Value| {
        let pos = at(&q[0]);
        let selected = state
            .update(
                &ChangeSet::of(doc.len(), []).unwrap(),
                Some(EditorSelection::single(pos, pos)),
            )
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(
            &syntax,
            &html_syntax_utf16(&selected).unwrap().unwrap()
        ));
        selected
    };
    for q in row["selection"].as_array().unwrap() {
        let selected = select(q);
        let parent = select_lr_parent_syntax_utf16(&selected)
            .unwrap()
            .map(|plan| {
                let main = plan.selection.unwrap().main();
                [main.from(), main.to()]
            });
        assert_eq!(json!(parent), q[1], "{label}: parent {q}");
        for (index, side) in [(2, Assoc::Before), (3, Assoc::After)] {
            let target = cursor_lr_syntax_utf16(&selected, side)
                .unwrap()
                .map(|plan| plan.selection.unwrap().main().head());
            assert_eq!(json!(target), q[index], "{label}: motion {q} {side:?}");
        }
    }
    for q in row["quotes"].as_array().unwrap() {
        let selected = select(q);
        let inserted = insert_bracket(&selected, &units(&q[1]))
            .unwrap()
            .map(|plan| {
                let state = plan.apply(&selected).unwrap().state;
                (state.text().to_lines(), state.selection().main().head())
            });
        assert_eq!(json!(inserted), q[2], "{label}: quote {q}");
    }
}

#[test]
fn stock_mounts_match_the_offline_pin_replay() {
    let mut rows = include_str!("fixtures/html_stock_unit_mounts.jsonl")
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let slot = Compartment::new();
    let first = rows.next().unwrap();
    let original = state_for(&first, &slot);
    check(&original, &first);
    let original_syntax = html_syntax_utf16(&original).unwrap().unwrap();
    let mut current = original.clone();
    for row in rows {
        let transition = &row["transition"];
        if let Some(edit) = transition["edit"].as_array() {
            let changes = ChangeSet::of(
                current.text().len(),
                [Change::new(
                    at(&edit[0])..at(&edit[1]),
                    current.to_text(&units(&edit[2])).unwrap(),
                )],
            )
            .unwrap();
            let updated = current.update(&changes, None).unwrap();
            assert_eq!(
                updated.inverse.apply(updated.state.text()).unwrap(),
                *current.text()
            );
            current = updated.state;
            assert!(!Arc::ptr_eq(
                &original_syntax,
                &html_syntax_utf16(&current).unwrap().unwrap()
            ));
            check(&current, &row);
        } else if transition["reconfigure"] == true {
            let state = reconfigure(&current, &slot, &language(&row));
            assert!(!Arc::ptr_eq(
                &html_syntax_utf16(&current).unwrap().unwrap(),
                &html_syntax_utf16(&state).unwrap().unwrap()
            ));
            check(&state, &row);
        } else if transition["retained"] == true {
            assert!(Arc::ptr_eq(
                &original_syntax,
                &html_syntax_utf16(&original).unwrap().unwrap()
            ));
            check(&original, &row);
        } else {
            check(&state_for(&row, &slot), &row);
        }
    }
}

#[test]
fn mount_modes_and_an_overridden_host_facet_do_not_change_retained_states() {
    let html = html_language();
    let slot = Compartment::new();
    let doc: Vec<_> = "<script type=importmap>{a: 1}</script><p onclick=f() style=color:red></p>"
        .encode_utf16()
        .collect();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        slot.of(html.utf16_extension()),
    )
    .unwrap();
    let facet =
        LanguageFacet::with_utf16_default(None, Some(LanguageData::default().with("probe", 'R')));
    let props = LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(facet.clone())));
    let stock = html.with_stock_mounts().with_node_props(&[props]);
    let mixed = reconfigure(&state, &slot, &stock);
    let syntax = html_syntax_utf16(&mixed).unwrap().unwrap();
    let mounts = syntax.mounts();
    assert_eq!(mounts.len(), 3);
    assert_eq!(
        mixed
            .language_data_at::<char>("probe", 0, Assoc::After)
            .unwrap(),
        ['R']
    );
    assert!(
        mixed
            .language_data_at::<char>("probe", mounts[0].range().start, Assoc::After)
            .unwrap()
            .is_empty()
    );
    assert_eq!(mounts[0].tree().root().name(), "SingleExpression");
    let css_only = reconfigure(&mixed, &slot, &stock.with_css_mounts());
    assert_eq!(
        html_syntax_utf16(&css_only)
            .unwrap()
            .unwrap()
            .mounts()
            .len(),
        1
    );
    let bare = reconfigure(&css_only, &slot, html);
    for state in [&state, &bare] {
        assert!(
            html_syntax_utf16(state)
                .unwrap()
                .unwrap()
                .mounts()
                .is_empty()
        );
    }
    assert_eq!(
        html_syntax_utf16(&mixed).unwrap().unwrap().mounts().len(),
        3
    );
    assert_eq!(
        html_syntax_utf16(&css_only)
            .unwrap()
            .unwrap()
            .mounts()
            .len(),
        1
    );
}

#[test]
fn the_existing_css_source_does_not_cross_into_script_mounts() {
    let source = r#"<p onclick="doIt()" style="color:re"></p><script>work()</script>"#;
    let doc: Vec<_> = source.encode_utf16().collect();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        html_language().with_stock_mounts().utf16_extension(),
    )
    .unwrap();
    let complete = css_completion_source();
    for word in ["doIt", "work"] {
        let caret = source.find(word).unwrap() + 1;
        assert!(complete(&state, caret, true).unwrap().is_none());
    }
    let caret = source.find("color:re").unwrap() + "color:re".len();
    let result = complete(&state, caret, true).unwrap().unwrap();
    let red: Vec<_> = "red".encode_utf16().collect();
    assert!(
        result
            .options
            .iter()
            .any(|option| option.label.as_ref() == red)
    );
}
