use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_languages::language::{
    lezer::{NodeProp, SyntaxTree},
    markdown::{
        MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser, markdown_syntax_utf16,
        markdown_utf16_with_code_languages,
    },
    sql::{
        SqlDialectSpec, SqlLanguage, SqlNamespace, SqlSchemaConfig,
        keyword_completion_support_utf16, schema_completion_support_utf16,
    },
};
use codemirror_state::utf16::{ChangeSpec, EditorSelection, EditorState, Extension, TextInput};
use serde_json::{Value, json};
use std::sync::Arc;

fn records(tree: &SyntaxTree) -> Vec<codemirror_syntax::SyntaxNode<'_>> {
    let mut stack = vec![tree.raw().root()];
    let mut rows = Vec::new();
    while let Some(n) = stack.pop() {
        rows.push(n);
        stack.extend(n.children().rev());
    }
    rows
}

#[test]
fn configured_sql_fence_keeps_records_and_routes_both_installed_sources() {
    let pin: Value = serde_json::from_str(include_str!("fixtures/sql_mounted.json")).unwrap();
    let marker = NodeProp::new();
    let dialect = SqlLanguage::define(SqlDialectSpec {
        keywords: "select from as where",
        types: "dtype",
        identifier_quotes: "[«",
        special_var: "@",
        operator_chars: "+",
        ..Default::default()
    })
    .configure_language(
        &[marker.add(|n| (n.name() == "Identifier").then_some(7u32))],
        Some("reports"),
    );
    let schema = SqlNamespace::Namespaces(vec![(
        "app.users".into(),
        SqlNamespace::Completions(vec!["id".into(), "odd name".into()]),
    )]);
    let extensions = Extension::group([
        markdown_utf16_with_code_languages(
            MarkdownConfig::default(),
            MarkdownUnitCodeConfig {
                code_languages: Arc::new([(
                    "reports".encode_utf16().collect(),
                    MarkdownUnitCodeParser::Sql(dialect.clone()),
                )]),
                ..Default::default()
            },
        ),
        schema_completion_support_utf16(
            &dialect,
            SqlSchemaConfig {
                schema: Some(&schema),
                ..Default::default()
            },
        ),
        keyword_completion_support_utf16(&dialect, true),
    ]);
    let doc = pin["prefix"].as_str().unwrap().to_owned()
        + &"x ".repeat(pin["repeat"].as_u64().unwrap() as usize)
        + pin["tail"].as_str().unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        extensions,
    )
    .unwrap();
    let mut prev = None;
    for (i, step) in pin["steps"].as_array().unwrap().iter().enumerate() {
        if i != 0 {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(pin["edits"][i - 1].clone()).unwrap();
            state = state
                .update_specs(
                    &[ChangeSpec {
                        range: from..to,
                        insert: TextInput::Units(&insert.encode_utf16().collect::<Vec<_>>()),
                    }],
                    None,
                )
                .unwrap()
                .state;
        }
        let mut view = codemirror_view::view::utf16::EditorView::new(state);
        let worker = codemirror_languages::language::markdown::markdown_code_worker_utf16();
        if i == 0 {
            let before = markdown_syntax_utf16(view.state()).unwrap().unwrap();
            let ticket = worker.pending(&view).unwrap().expect("pending fenced SQL");
            assert!(
                !worker
                    .run(&mut view, &ticket, 1, ())
                    .unwrap()
                    .unwrap()
                    .published
            );
            assert!(Arc::ptr_eq(
                &before,
                &markdown_syntax_utf16(view.state()).unwrap().unwrap()
            ));
        }
        while let Some(ticket) = worker.pending(&view).unwrap() {
            assert!(
                worker
                    .run(&mut view, &ticket, usize::MAX, ())
                    .unwrap()
                    .unwrap()
                    .published
            );
        }
        state = view.state().clone();
        let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
        let [code] = syntax.code_overlays() else {
            panic!("SQL mount missing at step {i}")
        };
        let mut hash = 2166136261u32;
        let mut stack = vec![(0, code.root_in_source())];
        while let Some((depth, n)) = stack.pop() {
            for v in [
                depth,
                usize::from(n.term()),
                n.range().start,
                n.range().end,
                n.prop(&marker).copied().unwrap_or(0) as usize,
            ] {
                hash = (hash ^ v as u32).wrapping_mul(16777619);
            }
            stack.extend(n.children().rev().map(|c| (depth + 1, c)));
        }
        let rows = records(code.tree());
        let old = prev.as_deref().map(
            |s: &codemirror_languages::language::markdown::MarkdownUnitSyntax| {
                s.code_overlays()[0].tree()
            },
        );
        // Each edit preserves the number and order of nodes in this fence.
        let shared = old.map_or(0, |tree| {
            records(tree)
                .into_iter()
                .zip(&rows)
                .filter(|(a, b)| a.shares_record(**b))
                .count()
        });
        let ranges = code
            .included_ranges()
            .iter()
            .map(|r| [r.start, r.end])
            .collect::<Vec<_>>();
        assert_eq!(
            json!([{"ranges":ranges,"count":rows.len(),"hash":hash,"shared":shared,"same":old.is_some_and(|t|std::ptr::eq(t,code.tree()))}]),
            step["rows"],
            "fence step {i}"
        );
        let doc = String::from_utf16(&state.text().to_units()).unwrap();
        for (j, needle) in ["u.id", "«x", "@name"].iter().enumerate() {
            let pos = doc[..doc.find(needle).unwrap() + needle.len()]
                .encode_utf16()
                .count();
            let decode = |s: &Vec<u16>| String::from_utf16(s).unwrap();
            let results = completion_sources_at(&state, pos)
                .unwrap()
                .iter()
                .map(|s| {
                    s(&state, pos, true).unwrap().map(|r| {
                        json!([
                            r.from,
                            r.to,
                            r.options
                                .iter()
                                .map(|o| json!([
                                    decode(&o.label),
                                    o.kind.as_ref().map(decode),
                                    o.insert.as_ref().map(decode)
                                ]))
                                .collect::<Vec<_>>()
                        ])
                    })
                })
                .collect::<Vec<_>>();
            assert_eq!(
                json!(results),
                step["probes"][j],
                "sources at {needle} step {i}"
            );
        }
        prev = Some(syntax);
    }
}
