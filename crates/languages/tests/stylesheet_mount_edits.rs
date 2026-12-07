use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::CompletionSource;
use codemirror_languages::language::{
    UnitMountParser,
    angular::{angular_syntax_utf16, angular_utf16_with_html_base},
    css::{css_language, utf16 as css},
    html::{HtmlRawBody, html_language, html_syntax_utf16},
    less::{less_language, utf16 as less},
    lezer::LANGUAGE_DATA,
    markdown::{MarkdownConfig, markdown_syntax_utf16, markdown_utf16_with_html_base},
    sass::{SassDialect, sass_language, utf16 as sass},
    utf16::{IndentContext, IndentOptions, foldable, get_indentation},
    vue::{vue_syntax_utf16, vue_utf16_with_html_base},
};
use codemirror_state::{
    Assoc,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput},
};
use serde_json::{Value, json};

fn unit(v: &Value) -> usize {
    v.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn custom_stylesheet_mounts_keep_services_across_quote_gaps_and_edits() {
    for row in include_str!("fixtures/stylesheet_mount_edits.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let dialect = row["dialect"].as_str().unwrap();
        let (parser, support, callback) = match dialect {
            "css" | "css-alt" => {
                let lang = if dialect == "css-alt" {
                    css_language()
                        .with_node_props(&[LANGUAGE_DATA.add(|node| node.is_top().then_some(None))])
                } else {
                    css_language().clone()
                };
                (
                    UnitMountParser::css(&lang),
                    css::css_completion_support(),
                    css::css_completion_source(),
                )
            }
            "less" => (
                UnitMountParser::less(less_language()),
                less::less_completion_support(),
                less::less_completion_source(),
            ),
            "sass" | "scss" => {
                let lang = sass_language(if dialect == "sass" {
                    SassDialect::Indented
                } else {
                    SassDialect::Scss
                });
                (
                    UnitMountParser::sass(lang),
                    sass::sass_completion_support(),
                    sass::sass_completion_source(),
                )
            }
            _ => unreachable!(),
        };
        let base = html_language().with_raw_body_mount(HtmlRawBody::Style, |_| true, parser);
        let config = MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        };
        let host = row["host"].as_str().unwrap();
        let extensions = Extension::group([
            match host {
                "markdown" => markdown_utf16_with_html_base(config, &base, support),
                "html" => Extension::group([base.utf16_extension(), support]),
                "angular" => angular_utf16_with_html_base(&base, support),
                "vue" => vue_utf16_with_html_base(&base, support),
                _ => unreachable!(),
            },
            css::CssPropertySnapshot::from_style_keys(
                ["height", "width"].map(|key| key.encode_utf16().collect::<Vec<_>>()),
            )
            .extension(),
        ]);
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let initial = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            extensions,
        )
        .unwrap();
        let at = unit(&row["at"]);
        let edit = |state: &EditorState, end, insert| {
            let change = ChangeSet::of(state.text().len(), [Change::new(at..end, insert)]).unwrap();
            state.update(&change, None).unwrap().state
        };
        let changed = edit(&initial, at + 2, Text::default());
        let restored = edit(
            &changed,
            at,
            initial.to_text(&[u16::from(b')'); 2]).unwrap(),
        );
        for (state, expected) in [
            (&initial, &row["before"]),
            (&changed, &row["after"]),
            (&restored, &row["before"]),
        ] {
            let (markdown, html, angular, vue);
            let mounts = match host {
                "markdown" => {
                    markdown = markdown_syntax_utf16(state).unwrap().unwrap();
                    markdown.html_overlays().unwrap()[0].mounts()
                }
                "html" => {
                    html = html_syntax_utf16(state).unwrap().unwrap();
                    html.mounts()
                }
                "angular" => {
                    angular = angular_syntax_utf16(state).unwrap().unwrap();
                    angular.host().mounts()
                }
                "vue" => {
                    vue = vue_syntax_utf16(state).unwrap().unwrap();
                    vue.host().mounts()
                }
                _ => unreachable!(),
            };
            let [mount] = mounts else {
                panic!("expected one {host} {dialect} mount")
            };
            assert_eq!(mount.included_ranges().len() > 1, host == "markdown");
            let mut stack = vec![(0, mount.tree().root_at(mount.range().start).unwrap())];
            let mut nodes = Vec::new();
            while let Some((depth, node)) = stack.pop() {
                let range = node.range();
                nodes.push(json!([
                    depth,
                    node.term(),
                    node.name(),
                    range.start,
                    range.end
                ]));
                stack.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            assert_eq!(json!(nodes), expected["nodes"], "{dialect} tree");
            for probe in expected["probes"].as_array().unwrap() {
                let pos = unit(&probe[0]);
                let active = state
                    .language_data_at::<CompletionSource>("autocomplete", pos, Assoc::Before)
                    .unwrap()
                    .iter()
                    .any(|source| Arc::ptr_eq(source, callback));
                let result = callback(state, pos, false).unwrap().map(|r| {
                    (
                        r.from,
                        r.options
                            .iter()
                            .map(|item| {
                                (
                                    String::from_utf16(&item.label).unwrap(),
                                    String::from_utf16(item.kind.as_ref().unwrap()).unwrap(),
                                )
                            })
                            .collect::<Vec<_>>(),
                    )
                });
                assert_eq!(json!([pos, active, result]), *probe, "{dialect} completion");
            }
            let ctx = IndentContext::new(state, IndentOptions::default()).unwrap();
            for line in expected["layout"].as_array().unwrap() {
                let (from, to) = (unit(&line[0]), unit(&line[1]));
                let fold = foldable(state, from..to).map(|r| [r.start, r.end]);
                assert_eq!(
                    json!([from, to, get_indentation(&ctx, from).unwrap(), fold]),
                    *line,
                    "{dialect} layout"
                );
            }
        }
    }
}
