use codemirror_autocomplete::autocomplete::utf16::{
    Completion, PickedCompletion, completion_sources_at,
};
use codemirror_languages::language::{
    lezer::{NodeProp, SyntaxTree, partial::ParseWrapper},
    sql::*,
};
use codemirror_state::utf16 as u;
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn pin() -> Value {
    serde_json::from_str(include_str!("fixtures/sql_exact_dialect.json")).unwrap()
}
fn units(v: &Value) -> Vec<u16> {
    serde_json::from_value(v.clone()).unwrap()
}
fn language(spec: &Value) -> (SqlLanguage, NodeProp<u8>) {
    let spec = SqlUnitDialectSpec {
        keywords: &units(&spec["keywords"]),
        types: &units(&spec["types"]),
        builtin: &units(&spec["builtin"]),
        operator_chars: &units(&spec["operatorChars"]),
        special_var: &units(&spec["specialVar"]),
        identifier_quotes: &units(&spec["identifierQuotes"]),
        ..Default::default()
    };
    let base = SqlLanguage::define_units(spec);
    let prop = NodeProp::new();
    let lang = base
        .configure_parser(
            SqlParserConfig {
                buffer_length: Some(32),
                props: &[prop.add(|n| match n.name() {
                    "Identifier" => Some(7),
                    "QuotedIdentifier" => Some(9),
                    _ => None,
                })],
                ..Default::default()
            },
            Some("units"),
        )
        .unwrap();
    assert_eq!(lang.unit_spec(), spec);
    assert!(std::ptr::eq(
        lang.unit_spec().keywords,
        base.unit_spec().keywords
    ));
    assert!(lang.try_spec().is_none() && lang.try_words().is_none());
    (lang, prop)
}
fn rows(t: &SyntaxTree, prop: &NodeProp<u8>) -> Value {
    let mut stack = vec![t.root()];
    let mut out = Vec::new();
    while let Some(n) = stack.pop() {
        out.push(json!([
            n.name(),
            n.range().start,
            n.range().end,
            n.prop(prop).copied().unwrap_or(0)
        ]));
        stack.extend(n.children().rev())
    }
    json!(out)
}
#[test]
fn exact_spec_drives_installed_sources_raw_rows_and_reconfiguration() {
    let p = &pin()["exact"];
    let (lang, prop) = language(&p["spec"]);
    let doc = units(&p["doc"]);
    let key = vec![0xd801, 120, 0xdc00, 0xd801];
    let schema = SqlNamespace::Namespaces(vec![(
        key,
        SqlNamespace::Completions(vec!["Upper name".encode_utf16().collect::<Vec<_>>().into()]),
    )]);
    let config = SqlUnitSchemaConfig {
        schema: Some(&schema),
        ..Default::default()
    };
    let mut calls = vec![];
    use codemirror_autocomplete::autocomplete::utf16::{
        CompletionApply, apply_shared_completion, insert_completion_text,
    };
    let shared = Arc::new_cyclic(|weak: &std::sync::Weak<PickedCompletion>| {
        let weak = weak.clone();
        PickedCompletion {
            apply: Some(CompletionApply::new(move |state, item, range| {
                assert!(std::ptr::eq(weak.upgrade().unwrap().as_ref(), item));
                let plan = insert_completion_text(state, range, &[112, 105, 99, 107, 0xdc00])?;
                state.prepare_transaction(&[plan.as_spec()]).map(Some)
            })),
            ..PickedCompletion::from(&Completion::new(
                &"shared".encode_utf16().collect::<Vec<_>>(),
            ))
        }
    });
    let ext = lang.utf16_support_units_with(false, config, true, |label, kind| {
        calls.push(json!([label, kind]));
        if label.first() == Some(&90) {
            shared.clone()
        } else {
            Arc::new(PickedCompletion::from(&Completion::new(label)))
        }
    });
    assert_eq!(json!(calls), p["calls"]);
    let slot = u::Compartment::new();
    let state = u::EditorState::new_with_extensions(
        u::TextInput::Units(&doc),
        u::EditorSelection::single(0, 0),
        u::Extension::group([slot.of(ext), sql_parse_clock_utf16(|| 0)]),
    )
    .unwrap();
    let sources = completion_sources_at(&state, 0).unwrap();
    assert_eq!(sources.len(), 2);
    let kws = || sources[1](&state, 0, true).unwrap().unwrap();
    let a = kws();
    let b = kws();
    assert_eq!(
        json!(
            a.options
                .iter()
                .zip(b.options.iter())
                .map(|(o, b)| json!([o.label, Arc::ptr_eq(o, &shared), Arc::ptr_eq(o, b)]))
                .collect::<Vec<_>>()
        ),
        p["keyword"]
    );
    let option = a.options.iter().find(|o| Arc::ptr_eq(o, &shared)).unwrap();
    let picked = apply_shared_completion(&state, a.from..a.to.unwrap_or(0), option)
        .unwrap()
        .unwrap()
        .apply()
        .unwrap();
    assert_eq!(json!(picked.state.text().to_units()), p["pick"]);
    for s in [&sources[0], &config.completion_source_for(&lang)] {
        let r = s(&state, doc.len(), true).unwrap().unwrap();
        assert_eq!(
            json!([
                r.from,
                r.options
                    .iter()
                    .map(|o| (&o.label, &o.insert))
                    .collect::<Vec<_>>()
            ]),
            p["child"]
        );
    }
    assert_eq!(
        rows(&lang.parse_raw_utf16(&doc, false).unwrap(), &prop),
        p["raw"]
    );
    assert_eq!(
        rows(sql_syntax_utf16(&state).unwrap().unwrap().tree(), &prop),
        p["installed"]
    );
    let replaced = state
        .prepare_transaction(&[u::TransactionSpec {
            effects: &[
                slot.reconfigure(SqlDialect::StandardSql.language().utf16_support(
                    false,
                    Default::default(),
                    false,
                )),
            ],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(
        rows(sql_syntax_utf16(&replaced).unwrap().unwrap().tree(), &prop),
        p["replaced"]
    );
}
#[test]
fn mounted_exact_sources_share_the_registration_and_follow_outer_edits() {
    use codemirror_languages::language::markdown::{
        MarkdownUnitCodeConfig, MarkdownUnitCodeParser, markdown_utf16_with_code_languages,
    };
    let p = &pin()["exact"];
    let (lang, _) = language(&p["spec"]);
    let doc = units(&p["doc"]);
    let schema = SqlNamespace::Namespaces(vec![(
        vec![0xd801, 120, 0xdc00, 0xd801],
        SqlNamespace::Completions(vec!["Upper name".encode_utf16().collect::<Vec<_>>().into()]),
    )]);
    let extra = lang.utf16_completion_support_units_with(
        SqlUnitSchemaConfig {
            schema: Some(&schema),
            ..Default::default()
        },
        true,
        |label, _| Arc::new(PickedCompletion::from(&Completion::new(label))),
    );
    let make = |text, syntax| {
        u::EditorState::new_with_extensions(
            u::TextInput::Units(text),
            u::EditorSelection::single(0, 0),
            u::Extension::group([syntax, extra.clone()]),
        )
        .unwrap()
    };
    let root = make(&doc, lang.utf16_extension(false));
    let sources = completion_sources_at(&root, 0).unwrap();
    let mut fenced = "head\n\n> ```units\n> ".encode_utf16().collect::<Vec<_>>();
    fenced.extend_from_slice(&doc);
    let end = fenced.len();
    fenced.extend("\n> ```".encode_utf16());
    let mut state = make(
        &fenced,
        markdown_utf16_with_code_languages(
            Default::default(),
            MarkdownUnitCodeConfig {
                code_languages: Arc::new([(
                    "units".encode_utf16().collect(),
                    MarkdownUnitCodeParser::Sql(lang),
                )]),
                ..Default::default()
            },
        ),
    );
    for (shift, row) in p["mounted"].as_array().unwrap().iter().enumerate() {
        if shift != 0 {
            state = state
                .update_specs(
                    &[u::ChangeSpec {
                        range: 0..0,
                        insert: u::TextInput::Units(&[33]),
                    }],
                    None,
                )
                .unwrap()
                .state;
        }
        let pos = end + shift;
        let local = completion_sources_at(&state, pos).unwrap();
        let r = local[0](&state, pos, true).unwrap().unwrap();
        let outer = completion_sources_at(&state, 1).unwrap();
        assert_eq!(
            json!([
                Arc::ptr_eq(&local[0], &sources[0]),
                Arc::ptr_eq(&local[1], &sources[1]),
                outer.iter().any(|s| Arc::ptr_eq(s, &sources[0])),
                r.from,
                r.options
                    .iter()
                    .map(|o| (&o.label, &o.insert))
                    .collect::<Vec<_>>()
            ]),
            *row
        );
    }
}

#[test]
fn unrelated_donor_is_visible_to_the_wrapper_but_not_shifted() {
    let p = &pin()["exact"];
    let (lang, prop) = language(&p["spec"]);
    let doc = units(&p["doc"]);
    let tree = Arc::new(
        codemirror_languages::language_data::json_language()
            .parse_utf16_ranges(&doc, std::slice::from_ref(&(0..doc.len())))
            .unwrap(),
    );
    let foreign = tree.clone();
    let expected = p["foreign"][0].clone();
    let wrap = ParseWrapper::new(move |inner, input| {
        assert_eq!(
            json!(
                input
                    .fragments
                    .iter()
                    .map(|f| json!([Arc::ptr_eq(&f.tree, &foreign), f.new.start, f.new.end]))
                    .collect::<Vec<_>>()
            ),
            expected
        );
        inner
    });
    let parser = lang
        .configure_parser(
            SqlParserConfig {
                wrap: Some(wrap),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let range = 0..doc.len();
    let out = parser
        .parse_utf16_with_donors(
            &doc,
            std::slice::from_ref(&range),
            false,
            &[SqlDonorSelection::foreign_interval(
                &tree,
                &doc,
                0,
                &(range.clone(), range.clone()),
                false,
                false,
            )],
        )
        .unwrap();
    assert_eq!(out.reused_subtrees, 0);
    assert_eq!(rows(&out.tree, &prop), p["foreign"][1]);
}
#[test]
fn custom_donor_lends_configured_rows_and_token_decisions_to_stock_parser() {
    let p = &pin()["exact"];
    let (lang, prop) = language(&p["spec"]);
    let mut doc = vec![40];
    for _ in 0..40 {
        doc.extend([107, 32, 0xd801, 120, 0xd801, 32]);
    }
    doc.extend([41, 59]);
    let range = 0..doc.len();
    let rs = std::slice::from_ref(&range);
    let donor = lang.reparse_utf16_ranges(&doc, rs, false, None).unwrap();
    let stock = SqlDialect::StandardSql
        .language()
        .configure_parser(
            SqlParserConfig {
                buffer_length: Some(32),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let out = stock
        .parse_utf16_with_donors(
            &doc,
            rs,
            false,
            &[SqlDonorSelection::interval(
                &donor,
                &(range.clone(), range.clone()),
                false,
                false,
            )],
        )
        .unwrap();
    for row in p["donorSamples"].as_array().unwrap() {
        let at = row[0].as_u64().unwrap() as usize;
        let sample = |t: &SyntaxTree| {
            let mut n = t.root();
            while let Some(c) = n.children().find(|c| c.range().contains(&at)) {
                n = c;
            }
            json!([
                n.name(),
                n.range().start,
                n.range().end,
                n.prop(&prop).copied().unwrap_or(0)
            ])
        };
        fn record(t: &SyntaxTree, at: usize) -> codemirror_syntax::SyntaxNode<'_> {
            let mut n = t.raw().root();
            while let Some(c) = n.children().find(|c| c.range().contains(&at)) {
                n = c;
            }
            n
        }
        assert_eq!(
            json!([
                at,
                sample(&donor.tree),
                sample(&out.tree),
                record(&donor.tree, at).shares_record(record(&out.tree, at))
            ]),
            *row
        );
    }
}

#[test]
fn scalar_sources_reject_unrepresentable_inputs_before_building() {
    let (lang, _) = language(&pin()["exact"]["spec"]);
    assert!(
        SqlKeywordCompletionSource::try_with_builder(&lang, false, |_, _| panic!(
            "unexpected callback"
        ))
        .is_none()
    );
    assert!(
        try_schema_completion_source(SqlSchemaConfig {
            schema: Some(&SqlNamespace::Completions(vec!["Upper name".into()])),
            dialect: SqlDialectSpec {
                identifier_quotes: "😀",
                ..Default::default()
            },
            ..Default::default()
        })
        .is_none()
    );
    assert!(
        try_keyword_completion_source_with_utf16(&lang, true, |_, _| panic!("unexpected callback"))
            .is_none()
    );
    let wrapped = lang
        .configure_parser(
            SqlParserConfig {
                wrap: Some(ParseWrapper::new(|p, _| p)),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let bytes = wrapped.parse(codemirror_state::Text::new("𐀀"));
    assert!(matches!(
        bytes.parse_error(),
        Some(codemirror_syntax::ParseError::InvalidInputRange { .. })
    ));
    assert!(bytes.parser_tree().is_none());
    let scalar = SqlLanguage::define_units(SqlUnitDialectSpec {
        keywords: &[97, 0xd800, 0xdc00],
        ..Default::default()
    });
    assert_eq!(scalar.try_spec().unwrap().keywords, "a𐀀");
}
fn snap(state: &u::EditorState) -> Value {
    let s = sql_syntax_utf16(state).unwrap().unwrap();
    let mut h = 2166136261u32;
    let mut stack = vec![s.tree().raw().root()];
    while let Some(n) = stack.pop() {
        for v in [
            n.term() as usize,
            n.range().start,
            n.range().end,
            n.is_packed() as usize,
        ] {
            h = (h ^ v as u32).wrapping_mul(16777619)
        }
        stack.extend(n.children().rev());
    }
    json!([s.parsed_to(), s.tree().root().range().end, h])
}
#[test]
fn timed_stock_initial_edit_and_idle_publications_match_pin() {
    let p = pin();
    let (lang, _) = language(&p["exact"]["spec"]);
    let doc = "/*😀*/ k;\n".repeat(550).encode_utf16().collect::<Vec<_>>();
    let bundle = lang.utf16_support(false, Default::default(), false);
    let make = |clock| {
        u::EditorState::new_with_extensions(
            u::TextInput::Units(&doc),
            u::EditorSelection::single(0, 0),
            u::Extension::group([bundle.clone(), clock]),
        )
        .unwrap()
    };
    for row in p["schedule"].as_array().unwrap() {
        let limit = row[0].as_u64().unwrap() as usize;
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let state = make(sql_parse_clock_utf16(move || {
            if c.fetch_add(1, Ordering::Relaxed) < limit {
                0
            } else {
                21
            }
        }));
        assert_eq!(snap(&state), row[1], "init {limit}");
        count.store(0, Ordering::Relaxed);
        let edited = state
            .update_specs(
                &[u::ChangeSpec {
                    range: 0..0,
                    insert: u::TextInput::Units(&[120]),
                }],
                None,
            )
            .unwrap()
            .state;
        assert_eq!(snap(&edited), row[2], "edit {limit}");
    }
    let starts = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = starts.clone();
    let early = lang
        .configure_parser(
            SqlParserConfig {
                wrap: Some(ParseWrapper::new(move |mut inner, input| {
                    let mut log = log.lock().unwrap();
                    log.push(json!(
                        input
                            .fragments
                            .iter()
                            .map(|f| json!([f.new.start, f.new.end, f.open_end]))
                            .collect::<Vec<_>>()
                    ));
                    if log.len() == 1 {
                        inner.stop_at(17);
                    }
                    inner
                })),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let state = u::EditorState::new_with_extensions(
        u::TextInput::Units(&doc),
        u::EditorSelection::single(0, 0),
        u::Extension::group([
            early.utf16_support(false, Default::default(), false),
            sql_parse_clock_utf16(|| 0),
        ]),
    )
    .unwrap();
    assert_eq!(snap(&state), p["earlyStop"]);
    assert_eq!(json!(*starts.lock().unwrap()), p["starts"]);
    for row in p["interrupts"].as_array().unwrap() {
        let mut view = EditorView::new(make(sql_parse_clock_utf16(|| 0)));
        view.set_viewport(Viewport::new(view.state().text(), 0..200, []).unwrap())
            .unwrap();
        let worker = sql_parse_worker_utf16();
        let t = worker.pending(&view).unwrap().unwrap();
        let mut samples = 0;
        worker
            .run(
                &mut view,
                &t,
                usize::MAX,
                SqlIdleClock {
                    now_ms: &mut || {
                        samples += 1;
                        if samples < 260 {
                            0
                        } else {
                            row[0].as_u64().unwrap()
                        }
                    },
                    input_pending: None,
                    time_remaining_ms: None,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(snap(view.state()), row[1], "interrupted {:?}", row[0]);
        assert_eq!(json!(worker.pending(&view).unwrap().is_some()), row[3]);
        let edited = view
            .state()
            .update_specs(
                &[u::ChangeSpec {
                    range: doc.len()..doc.len(),
                    insert: u::TextInput::Units(&[59]),
                }],
                None,
            )
            .unwrap()
            .state;
        assert_eq!(snap(&edited), row[2], "interrupted edit {:?}", row[0]);
    }
    let mut view = EditorView::new(make(sql_parse_clock_utf16(|| 0)));
    view.set_viewport(Viewport::new(view.state().text(), 0..3500, []).unwrap())
        .unwrap();
    let worker = sql_parse_worker_utf16();
    let mut now = 0;
    for (i, row) in p["wakes"].as_array().unwrap().iter().enumerate() {
        let t = worker.pending(&view).unwrap().unwrap();
        let mut samples = 0;
        worker
            .run(
                &mut view,
                &t,
                usize::MAX,
                SqlIdleClock {
                    now_ms: &mut || {
                        samples += 1;
                        if samples == [3, 12, usize::MAX, usize::MAX][i] {
                            now += 101
                        }
                        now
                    },
                    input_pending: None,
                    time_remaining_ms: None,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(json!([samples, snap(view.state())]), *row, "wake {i}");
    }
}
