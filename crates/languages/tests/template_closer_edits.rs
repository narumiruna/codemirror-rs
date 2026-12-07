use std::ops::Range;

use codemirror_languages::language::{
    TemplateBaseOverlay, UnitMountParser,
    html::html_language,
    javascript::{JavascriptTop, javascript_language},
    jinja::{JinjaDocument, jinja_language, jinja_syntax_utf16, jinja_utf16_extension},
    lezer::SyntaxNode,
    liquid::{LiquidDocument, liquid_language, liquid_syntax_utf16, liquid_utf16_extension},
    php::{PhpDocument, PhpOptions, PhpTop, php_language, php_syntax_utf16, php_utf16_extension},
    utf16::{IndentContext, IndentOptions, foldable, get_indentation},
};
use codemirror_state::{
    LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/template_closer_edits.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn nodes(root: SyntaxNode<'_>) -> Vec<Value> {
    let mut pending = vec![root];
    let mut rows = Vec::new();
    while let Some(node) = pending.pop() {
        rows.push(json!([node.name(), node.range().start, node.range().end]));
        pending.extend(node.children().rev());
    }
    rows
}

fn bounds(r: Range<usize>) -> [usize; 2] {
    [r.start, r.end]
}

fn snapshot(
    state: &EditorState,
    root: SyntaxNode<'_>,
    base: Option<&TemplateBaseOverlay>,
) -> Value {
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    let lines = (1..=state.text().line_count())
        .map(|i| {
            let r = state.text().line(i).unwrap().range;
            json!([
                r.start,
                r.end,
                foldable(state, r.clone()).map(bounds),
                get_indentation(&context, r.start).unwrap()
            ])
        })
        .collect::<Vec<_>>();
    let mut active = String::new();
    for pos in 0..=state.text().len() {
        for side in [-1., 0., 1.] {
            let probe = state
                .language_data_at_with_side::<char>("probe", pos, side)
                .unwrap();
            active.push(probe.first().copied().unwrap_or('-'));
        }
    }
    let ranges = base
        .into_iter()
        .flat_map(|b| b.ranges().iter().cloned().map(bounds))
        .collect::<Vec<_>>();
    let mounts = base
        .into_iter()
        .flat_map(|b| b.mounts())
        .map(|m| nodes(m.tree().root_at(m.range().start).unwrap()))
        .collect::<Vec<_>>();
    json!({"outer":nodes(root), "ranges":ranges,"base":base.map_or_else(Vec::new, |b| nodes(b.root())),"mounts":mounts,"lines":lines,"active":active})
}

fn check(state: &EditorState, row: &Value, which: &str, errors: &mut Vec<String>) {
    macro_rules! snap {
        ($func:ident) => {{
            let syntax = $func(state).unwrap().unwrap();
            snapshot(state, syntax.tree().root(), syntax.base_overlay())
        }};
    }
    let actual = match row["kind"].as_str().unwrap() {
        "jinja" => snap!(jinja_syntax_utf16),
        "liquid" => snap!(liquid_syntax_utf16),
        _ => snap!(php_syntax_utf16),
    };
    for (key, v) in actual.as_object().unwrap() {
        if *v != row[which][key] {
            errors.push(format!(
                "{} {} {which} {key}: {v} != {}",
                row["kind"], row["doc"], row[which][key]
            ));
        }
    }
}

fn update(
    state: &EditorState,
    range: Range<usize>,
    insert: &str,
    slot: &Compartment,
    ext: Option<Extension>,
) -> EditorState {
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(
            range,
            Text::from_units(&insert.encode_utf16().collect::<Vec<_>>()).unwrap(),
        )],
    )
    .unwrap();
    let effects = ext
        .into_iter()
        .map(|ext| slot.reconfigure(ext))
        .collect::<Vec<_>>();
    state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            effects: &effects,
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

#[test]
fn disjoint_mounts_and_services_follow_accepted_edits() {
    let mut errors = Vec::new();
    for row in records() {
        let js = javascript_language(Default::default());
        let parser = UnitMountParser::new(move |u, r| {
            js.parse_top_utf16_ranges(JavascriptTop::Script, u, r)
        });
        let (stock, alt) = match row["kind"].as_str().unwrap() {
            "jinja" => (
                jinja_utf16_extension(),
                jinja_language().with_base_parser(parser).utf16_extension(),
            ),
            "liquid" => (
                liquid_utf16_extension(),
                liquid_language().with_base_parser(parser).utf16_extension(),
            ),
            "php-program" => {
                let lang = php_language().configure(Some(PhpTop::Program), None);
                (
                    lang.with_stock_html_overlay().utf16_extension(),
                    lang.with_base_parser(parser).utf16_extension(),
                )
            }
            _ => (
                php_utf16_extension(),
                php_language().with_base_parser(parser).utf16_extension(),
            ),
        };
        let doc = row["doc"].as_str().unwrap();
        let slot = Compartment::new();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(0, 0),
            Extension::group([
                slot.of(stock.clone()),
                js.utf16_data(LanguageData::default().with("probe", 'J')),
                html_language().utf16_data(LanguageData::default().with("probe", 'H')),
            ]),
        )
        .unwrap();
        let at = row["at"].as_u64().unwrap() as usize;
        let token = row["token"].as_str().unwrap();
        let edited = update(&state, at..at + token.len(), "", &slot, None);
        let switched = update(&edited, 0..0, "", &slot, Some(alt));
        let restored = update(&switched, at..at, token, &slot, Some(stock));
        for (s, k) in [
            (&restored, "before"),
            (&switched, "configured"),
            (&edited, "after"),
            (&state, "before"),
        ] {
            check(s, &row, k, &mut errors);
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn removing_stock_support_keeps_the_exported_mixed_language() {
    for (stock, language) in [
        (jinja_utf16_extension(), jinja_language()),
        (liquid_utf16_extension(), liquid_language()),
    ] {
        let syntax = if language.name() == "jinja" {
            jinja_syntax_utf16
        } else {
            liquid_syntax_utf16
        };
        let slot = Compartment::new();
        let doc: Vec<_> = "<p>{{ x }}</p>".encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            slot.of(stock),
        )
        .unwrap();
        let next = update(
            &state,
            0..0,
            "",
            &slot,
            Some(language.with_html_overlay().utf16_extension()),
        );
        assert!(std::sync::Arc::ptr_eq(
            &syntax(&state).unwrap().unwrap(),
            &syntax(&next).unwrap().unwrap()
        ));
    }
}

#[test]
fn byte_documents_keep_recovered_text_and_fold_order() {
    let mut errors = Vec::new();
    for row in records() {
        let doc = row["doc"].as_str().unwrap();
        let at = row["at"].as_u64().unwrap() as usize;
        let mut edited = doc.to_owned();
        edited.replace_range(at..at + row["token"].as_str().unwrap().len(), "");
        for (doc, which) in [(doc, "before"), (edited.as_str(), "after")] {
            assert!(doc.is_ascii());
            macro_rules! query {
                ($parsed:expr, $name:expr) => {{
                    let parsed = $parsed;
                    let nodes = parsed
                        .nodes()
                        .map(|n| json!([($name)(n), n.range().start, n.range().end]))
                        .collect::<Vec<_>>();
                    let folds = row[which]["lines"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|l| {
                            parsed
                                .foldable(
                                    l[0].as_u64().unwrap() as usize,
                                    l[1].as_u64().unwrap() as usize,
                                )
                                .map(bounds)
                        })
                        .collect::<Vec<_>>();
                    (json!(nodes), json!(folds))
                }};
            }
            let (nodes, folds) = match row["kind"].as_str().unwrap() {
                "jinja" => query!(
                    JinjaDocument::parse(codemirror_state::Text::new(doc)),
                    |n: codemirror_languages::language::jinja::JinjaNode| n.name()
                ),
                "liquid" => query!(
                    LiquidDocument::parse(codemirror_state::Text::new(doc)),
                    |n: codemirror_languages::language::liquid::LiquidNode| n.kind().name()
                ),
                _ => query!(
                    PhpDocument::parse_with_options(
                        codemirror_state::Text::new(doc),
                        PhpOptions {
                            plain: row["kind"] == "php-program",
                            html: true
                        }
                    ),
                    |n: codemirror_languages::language::php::PhpNode| n.name()
                ),
            };
            let expected_folds = json!(
                row[which]["lines"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| &l[2])
                    .collect::<Vec<_>>()
            );
            for (k, actual, expected) in [
                ("outer", nodes, &row[which]["outer"]),
                ("folds", folds, &expected_folds),
            ] {
                if actual != *expected {
                    errors.push(format!(
                        "{} {which} {doc:?} {k}: {actual} != {expected}",
                        row["kind"]
                    ));
                }
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
