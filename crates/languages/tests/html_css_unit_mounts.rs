use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::{
    autocomplete::utf16::CompletionSource, brackets::utf16::insert_bracket,
};
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::language::{
    BidiIsolateOptions, TagModifier,
    css::{css_language, css_syntax_utf16},
    html::{html_language, html_syntax_utf16},
    lezer::{
        SyntaxTree, cursor_lr_syntax_utf16, select_lr_parent_syntax_utf16, unit_bidi_isolate_marks,
        unit_highlight_snapshot,
    },
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use codemirror_view::view::bidi::Direction;
use serde_json::{Value, json};

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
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

fn state_for(row: &Value) -> EditorState {
    let lines: Vec<_> = row["lines"].as_array().unwrap().iter().map(units).collect();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&[b'|' as u16])
                .into(),
            html_language().with_css_mounts().utf16_extension(),
            html_language().utf16_data(LanguageData::default().with("probe", 'H')),
            css_language().utf16_data(LanguageData::default().with("probe", 'C')),
        ]),
    )
    .unwrap()
}

fn check(state: &EditorState, row: &Value) {
    let label = &row["label"];
    let syntax = html_syntax_utf16(state).unwrap().unwrap();
    let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
    assert!(css_syntax_utf16(state).unwrap().is_none());
    let doc = state.text();
    assert_eq!(syntax.text(), doc);
    assert_eq!(json!(doc.to_lines()), row["lines"], "{label}");
    assert_eq!(
        tree_rows(syntax.tree()),
        tree_rows(&html_language().parse_utf16(&doc.to_units()).unwrap())
    );
    let css = css_language();
    let html = html_language();
    assert_eq!(
        html.find_regions_utf16(state).unwrap(),
        std::iter::once(0..doc.len()).collect::<Vec<_>>()
    );
    let regions = css.find_regions_utf16(state).unwrap();
    let expected = row["mounts"].as_array().unwrap();
    assert_eq!(syntax.mounts().len(), expected.len(), "{label}");
    assert_eq!(regions.len(), expected.len(), "{label}");
    for ((mount, region), want) in syntax.mounts().iter().zip(regions).zip(expected) {
        assert_eq!(json!(span(mount.range())), want["range"], "{label}");
        assert_eq!(mount.range(), region);
        assert_eq!(json!(mount.text().to_lines()), want["lines"], "{label}");
        assert_eq!(*mount.text(), doc.slice(mount.range()).unwrap());
        assert_eq!(mount.tree().root().range(), 0..mount.range().len());
        assert_eq!(
            tree_rows(mount.tree()),
            want["syntax"],
            "{label}, {}",
            want["range"]
        );
        assert!(mount.data_facet() == Some(css.data_facet()));
        if !mount.range().is_empty() {
            assert_eq!(
                snapshot.highlight_context(mount.range()),
                mount.tree().highlight_context()
            );
            assert_eq!(
                snapshot.highlight_context(mount.range().start - 1..mount.range().end),
                None
            );
        }
    }
    assert_eq!(
        snapshot.highlight_context(0..1),
        syntax.tree().highlight_context()
    );
    let mut expected_data = row["data"].as_str().unwrap().chars();
    for pos in 0..=doc.len() {
        for side in [Assoc::Before, Assoc::After] {
            let lang = expected_data.next().unwrap();
            assert_eq!(
                syntax.mount_at(pos, side).is_some(),
                lang == 'C',
                "{label} at {pos} {side:?}"
            );
            assert_eq!(
                css.is_active_at_utf16(state, pos, side).unwrap(),
                lang == 'C'
            );
            assert_eq!(
                html.is_active_at_utf16(state, pos, side).unwrap(),
                lang == 'H'
            );
            assert_eq!(
                state.language_data_at::<char>("probe", pos, side).unwrap(),
                [lang]
            );
            assert_eq!(
                state
                    .language_data_at::<CommentTokens>("commentTokens", pos, side)
                    .unwrap()[0]
                    .block
                    .as_ref()
                    .unwrap()
                    .0,
                if lang == 'C' { "/*" } else { "<!--" }
                    .encode_utf16()
                    .collect::<Vec<_>>()
            );
            assert!(
                state
                    .language_data_at::<CompletionSource>("autocomplete", pos, side)
                    .unwrap()
                    .is_empty()
            );
        }
    }
    assert!(expected_data.next().is_none());
    let full = 0..doc.len();
    let mut tags: Vec<(usize, usize, String)> = Vec::new();
    for item in snapshot.highlights(full.clone()).unwrap() {
        let names = item
            .tags
            .iter()
            .map(|tag| match (tag.name(), tag.modifiers()) {
                ("className", [TagModifier::Constant]) => "className.constant",
                (name, []) => name,
                other => panic!("unexpected highlight tag: {other:?}"),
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
    assert_eq!(json!(tags), row["highlights"], "highlights: {label}");
    for fold in row["folds"].as_array().unwrap() {
        let line = at(&fold[0][0])..at(&fold[0][1]);
        assert_eq!(
            json!(foldable(state, line).map(span)),
            fold[1],
            "{label} fold {fold}"
        );
    }
    let indent = IndentContext::new(state, IndentOptions::default()).unwrap();
    for q in row["indent"].as_array().unwrap() {
        assert_eq!(
            json!(get_indentation(&indent, at(&q[0])).unwrap()),
            q[1],
            "{label} indent {q}"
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
            "{label} bracket {q}"
        );
    }
    for q in row["selection"].as_array().unwrap() {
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
        let parent = select_lr_parent_syntax_utf16(&selected)
            .unwrap()
            .map(|plan| {
                let main = plan.selection.unwrap().main();
                [main.from(), main.to()]
            });
        assert_eq!(json!(parent), q[1], "{label} parent {q}");
        for (index, side) in [(2, Assoc::Before), (3, Assoc::After)] {
            let target = cursor_lr_syntax_utf16(&selected, side)
                .unwrap()
                .map(|plan| plan.selection.unwrap().main().head());
            assert_eq!(json!(target), q[index], "{label} motion {q} {side:?}");
        }
    }
    for q in row["quotes"].as_array().unwrap() {
        let pos = at(&q[0]);
        let selected = state
            .update(
                &ChangeSet::of(doc.len(), []).unwrap(),
                Some(EditorSelection::single(pos, pos)),
            )
            .unwrap()
            .state;
        let result = insert_bracket(&selected, &units(&q[1]))
            .unwrap()
            .map(|plan| {
                let state = plan.apply(&selected).unwrap().state;
                (state.text().to_lines(), state.selection().main().head())
            });
        assert_eq!(json!(result), q[2], "{label} quote {q}");
    }
    let marks = unit_bidi_isolate_marks(
        state,
        &[full],
        BidiIsolateOptions {
            always_isolate: true,
            text_direction: Direction::Ltr,
            per_line_text_direction: false,
        },
    )
    .unwrap();
    let iso: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            let dir = match mark.value.bidi_direction() {
                None => "auto",
                Some(Direction::Ltr) => "ltr",
                Some(Direction::Rtl) => "rtl",
            };
            json!([mark.from, mark.to, dir])
        })
        .collect();
    assert_eq!(json!(iso), row["iso"], "{label}: isolation");
}

#[test]
fn css_mounts_match_the_offline_pin_replay() {
    let mut cases = include_str!("fixtures/html_css_unit_mounts.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let pins = cases.next().unwrap();
    for case in pins["openerEdges"].as_array().unwrap() {
        let opening = format!("<style {}>", " ".repeat(at(&case[0])));
        let doc: Vec<_> = format!("{opening}p{{}}{}</style>", " ".repeat(at(&case[1])))
            .encode_utf16()
            .collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            html_language().with_css_mounts().utf16_extension(),
        )
        .unwrap();
        let active = [Assoc::Before, Assoc::After].map(|side| {
            css_language()
                .is_active_at_utf16(&state, opening.len(), side)
                .unwrap()
        });
        assert_eq!(json!(active), case[2]);
    }
    let first = cases.next().unwrap();
    let original = state_for(&first);
    check(&original, &first);
    let retained = html_syntax_utf16(&original).unwrap().unwrap();
    let mut current = original.clone();
    for row in cases {
        if let Some(edit) = row["edit"].as_array() {
            let changes = ChangeSet::of(
                current.text().len(),
                [Change::new(
                    at(&edit[0])..at(&edit[1]),
                    current.to_text(&units(&edit[2])).unwrap(),
                )],
            )
            .unwrap();
            let update = current.update(&changes, None).unwrap();
            assert_eq!(
                update.inverse.apply(update.state.text()).unwrap(),
                *current.text()
            );
            assert!(!Arc::ptr_eq(
                &retained,
                &html_syntax_utf16(&update.state).unwrap().unwrap()
            ));
            current = update.state;
            check(&current, &row);
        } else if row["label"] == "retained" {
            assert!(Arc::ptr_eq(
                &retained,
                &html_syntax_utf16(&original).unwrap().unwrap()
            ));
            check(&original, &row);
        } else {
            check(&state_for(&row), &row);
        }
    }
}

#[test]
fn mounts_are_opt_in_and_only_css() {
    let html = html_language();
    let slot = Compartment::new();
    let plain = EditorState::new_with_extensions(
        TextInput::Units(&"<main><style>p{}</style><script>x()</script><p style=width:2px onclick='x()'></p></main>".encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0), slot.of(html.utf16_extension()),
    ).unwrap();
    let old = html_syntax_utf16(&plain).unwrap().unwrap();
    assert!(old.mounts().is_empty());
    let mut plan = TransactionPlan::new(ChangeSet::of(plain.text().len(), []).unwrap());
    let mixed = html.with_css_mounts().configure(None, None);
    plan.effects.push(slot.reconfigure(mixed.utf16_extension()));
    let state = plan.apply(&plain).unwrap().state;
    let syntax = html_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(syntax.mounts().len(), 2);
    assert_eq!(tree_rows(syntax.tree()), tree_rows(old.tree()));
    assert!(old.mounts().is_empty());
    assert_eq!(
        tree_rows(&mixed.parse_utf16(&plain.text().to_units()).unwrap()),
        tree_rows(old.tree())
    );
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
    plan.effects.push(slot.reconfigure(html.utf16_extension()));
    let unmounted = plan.apply(&state).unwrap().state;
    assert!(
        html_syntax_utf16(&unmounted)
            .unwrap()
            .unwrap()
            .mounts()
            .is_empty()
    );
    assert!(
        css_language()
            .find_regions_utf16(&unmounted)
            .unwrap()
            .is_empty()
    );
    assert_eq!(syntax.mounts().len(), 2);
}
