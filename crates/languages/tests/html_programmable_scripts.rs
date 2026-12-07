use codemirror_autocomplete::autocomplete::utf16::CompletionSource;
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::language::{
    UnitMountParser,
    html::{html_language, html_syntax_utf16},
    javascript::{
        JavascriptOptions, JavascriptTop, javascript_language,
        utf16::{local_completion_source, local_completion_support},
    },
    markdown::{MarkdownConfig, markdown_syntax_utf16, markdown_utf16_with_html_base},
};
use codemirror_state::{
    LanguageData,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput},
};
use serde_json::{Value, json};
use std::sync::Arc;

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn mapped_script_trees_and_routes_follow_disjoint_changes() {
    for line in include_str!("fixtures/html_programmable_scripts.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = row["doc"].as_str().unwrap();
        let tag = row["tag"].as_str().unwrap();
        let dialect = row["dialect"].as_str().unwrap();
        let quoted = row["quoted"].as_bool().unwrap();
        let js = javascript_language(JavascriptOptions {
            jsx: dialect.ends_with('x'),
            typescript: dialect.starts_with('t'),
        });
        let parser = UnitMountParser::new(move |u, r| {
            js.parse_top_utf16_ranges(JavascriptTop::Script, u, r)
        });
        let html = html_language().with_stock_mounts();
        let html = if tag == "attr" {
            html.with_attribute_mount(units("onclick"), Some(vec![]), parser)
        } else {
            let probe = units("data-probe");
            html.with_tag_mount(
                units(tag),
                move |attrs| attrs.contains_key(probe.as_slice()),
                parser,
            )
        };
        let extension = if quoted {
            markdown_utf16_with_html_base(
                MarkdownConfig {
                    complete_html_tags: false,
                    ..Default::default()
                },
                &html,
                Extension::default(),
            )
        } else {
            html.utf16_extension()
        };
        let initial = EditorState::new_with_extensions(
            TextInput::Units(&units(doc)),
            EditorSelection::single(0, 0),
            Extension::group([
                extension,
                local_completion_support(),
                js.utf16_data(LanguageData::default().with("probe", true)),
            ]),
        )
        .unwrap();
        let changes = ChangeSet::of(
            initial.text().len(),
            row["changes"].as_array().unwrap().iter().map(|c| {
                Change::new(
                    c["from"].as_u64().unwrap() as usize..c["to"].as_u64().unwrap() as usize,
                    Text::from_units(&units(c["insert"].as_str().unwrap())).unwrap(),
                )
            }),
        )
        .unwrap();
        let changed = initial.update(&changes, None).unwrap().state;
        let restored = changed
            .update(&changes.invert(initial.text()).unwrap(), None)
            .unwrap()
            .state;
        for (state, key) in [
            (&initial, "original"),
            (&changed, "changed"),
            (&restored, "original"),
        ] {
            let name = format!("{dialect} {tag} quoted={quoted} {key}");
            let html;
            let md;
            let mounts = if quoted {
                md = markdown_syntax_utf16(state).unwrap().unwrap();
                md.html_overlays().unwrap()[0].mounts()
            } else {
                html = html_syntax_utf16(state).unwrap().unwrap();
                html.mounts()
            };
            let [mount] = mounts else {
                panic!("{name}: expected one mounted parser")
            };
            assert_eq!(mount.included_ranges().len() > 1, quoted, "{name}");
            let mut stack = vec![(0, mount.tree().root_at(mount.range().start).unwrap())];
            let mut nodes = vec![];
            let mut packed = String::new();
            while let Some((depth, node)) = stack.pop() {
                nodes.push(json!([
                    depth,
                    node.term(),
                    node.range().start,
                    node.range().end
                ]));
                packed.push(if node.is_packed() { '1' } else { '0' });
                stack.extend(node.children().rev().map(|n| (depth + 1, n)));
            }
            let expected = &row[key];
            for c in expected["completion"].as_array().unwrap() {
                let pos = c[0].as_u64().unwrap() as usize;
                let callback = local_completion_source();
                let active = state
                    .language_data_at::<CompletionSource>(
                        "autocomplete",
                        pos,
                        codemirror_state::Assoc::Before,
                    )
                    .unwrap()
                    .iter()
                    .any(|s| Arc::ptr_eq(s, callback));
                let result = active
                    .then(|| callback(state, pos, true).unwrap())
                    .flatten()
                    .map(|r| {
                        (
                            r.from,
                            r.options
                                .iter()
                                .map(|o| {
                                    (
                                        String::from_utf16_lossy(&o.label),
                                        o.kind.as_deref().map(String::from_utf16_lossy),
                                    )
                                })
                                .collect::<Vec<_>>(),
                        )
                    });
                assert_eq!(
                    json!([pos, active, result]),
                    *c,
                    "{name}: local completions"
                );
            }
            assert_eq!(
                json!(nodes),
                expected["nodes"],
                "{name} complete inner tree"
            );
            assert_eq!(
                json!(packed),
                expected["packed"],
                "{name} tree buffer membership"
            );
            let sides = if quoted {
                &[-1., 0., 1.][..]
            } else {
                &[-2., -1., 0., 1., 2., 4.][..]
            };
            let mut runs = expected["runs"].as_array().unwrap().iter().peekable();
            let mut rebased = expected["rebased"].as_array().unwrap().iter().peekable();
            let mut names = "";
            let mut expected_row = "";
            for pos in 0..=state.text().len() {
                if runs.peek().is_some_and(|r| r[0] == pos) {
                    expected_row = runs.next().unwrap()[1].as_str().unwrap();
                }
                if rebased.peek().is_some_and(|r| r[0] == pos) {
                    names = rebased.next().unwrap()[1].as_str().unwrap();
                }
                for (&side, word) in sides.iter().zip(names.split('|')) {
                    if !word.is_empty() {
                        let local = pos - 2 * mount.range().start;
                        assert_eq!(
                            mount.tree().raw().cold_name_at(local, side),
                            Some(word),
                            "{name}: rebased name at {pos} side {side}"
                        );
                    }
                }
                for (&side, want) in sides.iter().zip(expected_row.bytes()) {
                    let active = !state
                        .language_data_at_with_side::<bool>("probe", pos, side)
                        .unwrap()
                        .is_empty();
                    if side == -1.0 || side == 1.0 {
                        let assoc = if side < 0.0 {
                            codemirror_state::Assoc::Before
                        } else {
                            codemirror_state::Assoc::After
                        };
                        assert_eq!(
                            js.is_active_at_utf16(state, pos, assoc).unwrap(),
                            want != b'-',
                            "{name}: active at {pos} side {side}"
                        );
                    }
                    let jsx = active
                        && state
                            .language_data_at_with_side::<CommentTokens>("commentTokens", pos, side)
                            .unwrap()
                            .first()
                            .and_then(|c| c.block.as_ref())
                            .is_some_and(|(open, _)| open.as_slice() == [123, 47, 42]);
                    assert_eq!(
                        if jsx {
                            'X'
                        } else if active {
                            'J'
                        } else {
                            '-'
                        },
                        char::from(want),
                        "{name}: pos={pos} side={side}"
                    );
                }
            }
        }
    }
}
