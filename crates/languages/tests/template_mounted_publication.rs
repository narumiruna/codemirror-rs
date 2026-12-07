use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_languages::{
    language::{
        TemplateLayer, TemplateMixedError, TemplateMixedParser,
        angular::{angular_extension, angular_syntax_utf16, angular_utf16_with_html_base},
        html::html_language,
        javascript::javascript_language,
        jinja::{jinja_language, jinja_utf16_extension},
        lezer::{ParseError, SyntaxTree, unit_highlight_snapshot},
        liquid::{liquid_language, liquid_utf16_extension},
        php::{php_language, php_utf16_extension},
        template_view_worker_utf16, template_viewport_extension_utf16,
        vue::{vue_extension, vue_syntax_utf16, vue_utf16_with_html_base},
    },
    language_data::json_language,
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, TextInput, TransactionChanges,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

fn extension(kind: &str, configured: bool) -> Extension {
    let base = html_language().with_stock_mounts().with_json_script_mount(
        |attrs| {
            attrs.get("probe".encode_utf16().collect::<Vec<_>>().as_slice())
                == Some(&[u16::from(b'y')].as_slice())
        },
        json_language().configure(Some(true), None),
    );
    match (kind, configured) {
        ("angular", true) => angular_utf16_with_html_base(&base, Extension::default()),
        ("angular", false) => angular_extension(),
        ("vue", true) => vue_utf16_with_html_base(&base, Extension::default()),
        ("vue", false) => vue_extension(),
        ("jinja", true) => jinja_language().with_html_base(&base).utf16_extension(),
        ("jinja", false) => jinja_utf16_extension(),
        ("liquid", true) => liquid_language().with_html_base(&base).utf16_extension(),
        ("liquid", false) => liquid_utf16_extension(),
        ("php", true) => php_language().with_html_base(&base).utf16_extension(),
        ("php", false) => php_utf16_extension(),
        _ => unreachable!(),
    }
}

#[test]
fn configured_viewport_validates_the_strict_body_only_when_reached() {
    use codemirror_languages::language::html::utf16::{
        html_completion_source, html_completion_support,
    };
    use codemirror_state::{ConfigurationError, EditError};
    for line in include_str!("fixtures/template_mounted_publication.jsonl").lines() {
        let r: Value = serde_json::from_str(line).unwrap();
        if r["configured"] != true {
            continue;
        }
        let kind = r["kind"].as_str().unwrap();
        let at = r["at"].as_u64().unwrap() as usize;
        let doc = format!(
            "<!--😀{}-->{}",
            ".".repeat(3100),
            r["tail"].as_str().unwrap()
        )
        .encode_utf16()
        .collect::<Vec<_>>();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            template_viewport_extension_utf16(Extension::group([
                extension(kind, true),
                html_language().utf16_data(LanguageData::default().with("probe", 'H')),
                json_language().utf16_data(LanguageData::default().with("probe", 'Q')),
                if kind == "php" {
                    Extension::default()
                } else {
                    html_completion_support(html_completion_source().clone())
                },
            ])),
        )
        .unwrap();
        let check = |s: &EditorState, full: bool| {
            assert_eq!(
                TemplateMixedParser::published_to_utf16(s).unwrap(),
                Some(if full { doc.len() } else { 3000 })
            );
            assert_eq!(
                adopted_layers(kind, s),
                r[if full { "full" } else { "early" }]
            );
            assert_eq!(
                json!(
                    s.language_data_at::<char>("probe", at, Assoc::Before)
                        .unwrap()
                        .first()
                ),
                r[if full { "after" } else { "before" }]
            );
            assert_eq!(
                completion_sources_at(s, at).unwrap().len(),
                r[if full {
                    "sourcesAfter"
                } else {
                    "sourcesBefore"
                }]
                .as_array()
                .unwrap()
                .len()
            );
        };
        check(&state, false);
        let worker = template_view_worker_utf16();
        let mut bad = EditorView::new(state.clone());
        let stale = worker.pending(&bad).unwrap().unwrap();
        bad.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: at..at + 1,
                insert: TextInput::Units(&[33]),
            }])),
            ..Default::default()
        }])
        .unwrap();
        check(bad.state(), false);
        assert!(worker.run(&mut bad, &stale, 1000, ()).unwrap().is_none());
        let ticket = worker.pending(&bad).unwrap().unwrap();
        assert!(
            matches!(worker.run(&mut bad,&ticket,1000,()),Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {offset,..}))) if offset == at)
        );
        check(bad.state(), false);
        let mut valid = EditorView::new(state);
        let ticket = worker.pending(&valid).unwrap().unwrap();
        assert!(
            worker
                .run(&mut valid, &ticket, 1000, ())
                .unwrap()
                .unwrap()
                .published
        );
        check(valid.state(), true);
    }
}

fn adopted_layers(kind: &str, s: &EditorState) -> Value {
    use codemirror_languages::language::{
        jinja::jinja_syntax_utf16, liquid::liquid_syntax_utf16, php::php_syntax_utf16,
    };
    let row = |tree: &SyntaxTree, at| {
        let n = tree.root_at(at).unwrap();
        json!([n.name(), n.range().start, n.range().end])
    };
    macro_rules! host {
        ($s:expr) => {{
            let syntax = $s.unwrap().unwrap();
            let h = syntax.host();
            let mut v = vec![row(h.tree(), 0)];
            v.extend(h.mounts().iter().map(|m| row(m.tree(), m.range().start)));
            v
        }};
    }
    macro_rules! outer {
        ($s:expr) => {{
            let syntax = $s.unwrap().unwrap();
            let mut v = vec![row(syntax.tree(), 0)];
            if let Some(base) = syntax.base_overlay() {
                v.push(row(base.tree(), base.ranges()[0].start));
                v.extend(base.mounts().iter().map(|m| row(m.tree(), m.range().start)));
            }
            v
        }};
    }
    json!(match kind {
        "angular" => host!(angular_syntax_utf16(s)),
        "vue" => host!(vue_syntax_utf16(s)),
        "jinja" => outer!(jinja_syntax_utf16(s)),
        "liquid" => outer!(liquid_syntax_utf16(s)),
        "php" => outer!(php_syntax_utf16(s)),
        _ => unreachable!(),
    })
}

#[test]
fn stock_factory_publishes_all_layers_and_routes_only_after_adoption() {
    for line in include_str!("fixtures/template_mounted_publication.jsonl").lines() {
        let r: Value = serde_json::from_str(line).unwrap();
        if r["configured"] == true {
            continue;
        }
        let kind = r["kind"].as_str().unwrap();
        let at = r["at"].as_u64().unwrap() as usize;
        let doc = format!(
            "<!--😀{}-->{}",
            ".".repeat(3100),
            r["tail"].as_str().unwrap()
        )
        .encode_utf16()
        .collect::<Vec<_>>();
        let ext = Extension::group([
            extension(kind, false),
            html_language().utf16_data(LanguageData::default().with("probe", 'H')),
            javascript_language(Default::default())
                .utf16_data(LanguageData::default().with("probe", 'J')),
        ]);
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            ext.clone(),
        )
        .unwrap();
        // The HTML token crosses the viewport. Its JavaScript tree stops at
        // 3001, but the replacement still routes language data on its anchor.
        let crossing = format!("<script>{}</script>", "x;".repeat(1700))
            .encode_utf16()
            .collect::<Vec<_>>();
        let partial = EditorState::new_with_extensions(
            TextInput::Units(&crossing),
            EditorSelection::single(0, 0),
            ext.clone(),
        )
        .unwrap();
        assert_eq!(
            adopted_layers(kind, &partial),
            r["crossingScript"]["layers"]
        );
        let data = [2999, 3000, 3001, 3200, 3407, 3408].map(|at| {
            partial
                .language_data_at::<char>("probe", at, Assoc::Before)
                .unwrap()
                .first()
                .copied()
                .unwrap_or('-')
        });
        assert_eq!(json!(data), r["crossingScript"]["data"]);
        if let Some(rows) = r["prefixSides"].as_array() {
            let with_region = "ab{{n}}"
                .encode_utf16()
                .chain(doc.iter().copied())
                .collect::<Vec<_>>();
            let partial = EditorState::new_with_extensions(
                TextInput::Units(&with_region),
                EditorSelection::single(0, 0),
                ext,
            )
            .unwrap();
            for (i, row) in rows.iter().enumerate() {
                let actual = [-2., -1., 0., 1., 2., 4.]
                    .into_iter()
                    .map(|side| {
                        partial
                            .language_data_at_with_side::<char>("probe", i, side)
                            .unwrap()
                            .first()
                            .copied()
                            .unwrap_or('-')
                    })
                    .collect::<String>();
                assert_eq!(json!(actual), *row, "{kind} prefix sides at {i}");
            }
        }
        let check = |s: &EditorState, full: bool| {
            assert_eq!(
                TemplateMixedParser::published_to_utf16(s).unwrap(),
                Some(if full { doc.len() } else { 3000 }),
                "{kind}"
            );
            assert_eq!(
                adopted_layers(kind, s),
                r[if full { "full" } else { "early" }],
                "{kind}"
            );
            let data = s
                .language_data_at::<char>("probe", at, Assoc::Before)
                .unwrap();
            assert_eq!(
                json!(data.first()),
                r[if full { "after" } else { "before" }],
                "{kind}"
            );
            assert_eq!(
                json!(
                    completion_sources_at(s, at)
                        .unwrap()
                        .into_iter()
                        .map(|source| {
                            source(s, at, true).unwrap().map(|result| {
                                json!([
                                    result.from,
                                    result.options.len(),
                                    result
                                        .options
                                        .iter()
                                        .any(|o| o.label[..] == [u16::from(b'n')])
                                ])
                            })
                        })
                        .collect::<Vec<_>>()
                ),
                r[if full {
                    "sourcesAfter"
                } else {
                    "sourcesBefore"
                }],
                "{kind}"
            );
            let h = unit_highlight_snapshot(s).unwrap().unwrap();
            assert_eq!(
                h.highlights(at..at + 1)
                    .unwrap()
                    .any(|s| s.tags.iter().any(|t| t.name() == "number")),
                full,
                "{kind} number tag"
            );
        };
        check(&state, false);
        let mut view = EditorView::new(state.clone());
        let worker = template_view_worker_utf16();
        let first = worker.pending(&view).unwrap().unwrap();
        let step = worker.run(&mut view, &first, 1, ()).unwrap().unwrap();
        assert_eq!(step.rounds, 1);
        assert!(!step.published);
        let stale = worker.pending(&view).unwrap().unwrap();
        // Keep the geometry and grammar, but change the accepted source revision.
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: at..at + 1,
                insert: TextInput::Units(&[51]),
            }])),
            ..Default::default()
        }])
        .unwrap();
        check(view.state(), false);
        assert!(
            worker
                .run(&mut view, &stale, usize::MAX, ())
                .unwrap()
                .is_none()
        );
        let early = view.state().clone();
        let mut done = false;
        for _ in 0..256 {
            let ticket = worker.pending(&view).unwrap().unwrap();
            let step = worker.run(&mut view, &ticket, 1, ()).unwrap().unwrap();
            assert!(step.rounds <= 1);
            if step.published {
                done = true;
                break;
            }
            assert_eq!(
                TemplateMixedParser::published_to_utf16(view.state()).unwrap(),
                Some(3000)
            );
        }
        assert!(done);
        check(view.state(), true);
        check(&early, false);
        assert!(worker.pending(&view).unwrap().is_none());
    }
}

#[test]
fn ready_publication_survives_filtering_but_cannot_cross_revisions() {
    use codemirror_state::utf16::{CandidateFilterResult, StateConfig};
    use std::sync::{Arc, Mutex};
    let captured = Arc::new(Mutex::new(None));
    let filter = StateConfig::default().with_candidate_filter({
        let captured = captured.clone();
        move |tr| {
            let mut slot = captured.lock().unwrap();
            if slot.is_none() && !tr.plan().effects.is_empty() {
                let mut plan = tr.plan().clone();
                *slot = Some(std::mem::take(&mut plan.effects));
                Ok(CandidateFilterResult::Replace(plan))
            } else {
                Ok(CandidateFilterResult::Keep)
            }
        }
    });
    let doc = format!("<!--{}--><script>x</script>", ".".repeat(3100))
        .encode_utf16()
        .collect::<Vec<_>>();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        Extension::group([php_utf16_extension(), filter.into()]),
    )
    .unwrap();
    let mut view = EditorView::new(state.clone());
    view.set_viewport(
        codemirror_view::view::utf16::Viewport::new(state.text(), 0..3000, []).unwrap(),
    )
    .unwrap();
    let worker = template_view_worker_utf16();
    let wake = |v: &mut EditorView, rounds| {
        let ticket = worker.pending(v).unwrap().unwrap();
        worker.run(v, &ticket, rounds, ()).unwrap().unwrap()
    };
    assert!(!wake(&mut view, 1000).published);
    assert_eq!(
        TemplateMixedParser::published_to_utf16(view.state()).unwrap(),
        Some(3000)
    );
    view.dispatch(&[TransactionSpec {
        selection: Some(&EditorSelection::single(1, 1)),
        ..Default::default()
    }])
    .unwrap();
    let retry = wake(&mut view, 0);
    assert_eq!(retry.rounds, 0);
    assert!(retry.published);
    // Replay the accepted effect on a different same-length source. Its parser
    // identity is unchanged, but the effect cannot install the former tree.
    let branch = state
        .update_specs(
            &[ChangeSpec {
                range: 12..13,
                insert: TextInput::Units(&[33]),
            }],
            None,
        )
        .unwrap()
        .state;
    let effects = captured.lock().unwrap().clone().unwrap();
    let branch = branch
        .prepare_transaction(&[TransactionSpec {
            effects: &effects,
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(
        TemplateMixedParser::published_to_utf16(&branch).unwrap(),
        Some(3000)
    );
}

#[test]
fn an_edit_to_a_complete_document_cannot_force_all_nested_work() {
    let doc = "<script>0</script>".encode_utf16().collect::<Vec<_>>();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        angular_extension(),
    )
    .unwrap();
    assert_eq!(
        TemplateMixedParser::published_to_utf16(&state).unwrap(),
        Some(doc.len())
    );
    // HTML can cross the entire body in one token. The JavaScript mount must
    // still respect the same total round allowance as its host.
    let body = "x;".repeat(8000).encode_utf16().collect::<Vec<_>>();
    let next = state
        .update_specs(
            &[ChangeSpec {
                range: 8..9,
                insert: TextInput::Units(&body),
            }],
            None,
        )
        .unwrap()
        .state;
    let len = next.text().len();
    assert_ne!(
        TemplateMixedParser::published_to_utf16(&next).unwrap(),
        Some(len)
    );
    let mut view = EditorView::new(next);
    let worker = template_view_worker_utf16();
    for _ in 0..100 {
        let ticket = worker.pending(&view).unwrap().unwrap();
        let step = worker.run(&mut view, &ticket, 500, ()).unwrap().unwrap();
        assert!(step.rounds <= 500);
        if step.published && step.target == len {
            break;
        }
    }
    assert_eq!(
        TemplateMixedParser::published_to_utf16(view.state()).unwrap(),
        Some(len)
    );
    assert_eq!(
        angular_syntax_utf16(view.state())
            .unwrap()
            .unwrap()
            .host()
            .mounts()[0]
            .tree()
            .root()
            .range()
            .end,
        body.len()
    );
}

#[test]
fn a_small_script_in_the_viewport_uses_its_own_input_limit() {
    let js = javascript_language(Default::default());
    let mut doc = format!("<script>3;</script><!--{}-->", ".".repeat(3100))
        .encode_utf16()
        .collect::<Vec<_>>();
    doc.resize((1 << 20) + 1, 32);
    let s = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        angular_extension(),
    )
    .unwrap();
    assert_eq!(
        TemplateMixedParser::published_to_utf16(&s).unwrap(),
        Some(3000)
    );
    assert!(js.is_active_at_utf16(&s, 9, Assoc::Before).unwrap());
}

fn parse(
    p: &TemplateMixedParser,
    doc: &[u16],
    at: usize,
) -> Result<Vec<TemplateLayer>, TemplateMixedError> {
    let mut job = p.start_utf16(doc.to_vec(), at);
    for _ in 0..512 {
        if let Some(tree) = job.advance(1)? {
            return Ok(tree);
        }
    }
    panic!("mixed job did not finish");
}

#[test]
fn a_strict_tail_mount_only_fails_the_job_that_enters_it() {
    for line in include_str!("fixtures/template_mounted_publication.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let kind = row["kind"].as_str().unwrap();
        let configured = row["configured"].as_bool().unwrap();
        let mut doc: Vec<u16> = format!(
            "<!--😀{}-->{}",
            ".".repeat(3100),
            row["tail"].as_str().unwrap()
        )
        .encode_utf16()
        .collect();
        let s = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            extension(kind, configured),
        )
        .unwrap();
        let p = TemplateMixedParser::from_state_utf16(&s).unwrap().unwrap();
        let layers = |doc: &[u16], at| {
            parse(&p, doc, at)
                .unwrap()
                .iter()
                .map(|l| {
                    let root = l.tree.root_at(l.included[0].start).unwrap();
                    json!([root.name(), root.range().start, root.range().end])
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(json!(layers(&doc, 3000)), row["early"], "{kind} early");
        assert_eq!(json!(layers(&doc, doc.len())), row["full"], "{kind} EOF");
        let at = row["at"].as_u64().unwrap() as usize;
        if let Some(error) = row["error"].as_u64() {
            // The native configured attachment still validates its strict route
            // synchronously; only the stock factories select the view worker.
            assert!(
                s.update_specs(
                    &[ChangeSpec {
                        range: at..at + 1,
                        insert: TextInput::Units(&[33])
                    }],
                    None
                )
                .is_err()
            );
            assert!(
                template_view_worker_utf16()
                    .pending(&EditorView::new(s))
                    .unwrap()
                    .is_none()
            );
            doc[at] = u16::from(b'!');
            assert_eq!(json!(layers(&doc, 3000)), row["early"]);
            assert!(
                matches!(parse(&p,&doc,doc.len()),Err(TemplateMixedError::Parse(ParseError::UnexpectedToken{offset,..})) if offset==error as usize)
            );
        }
    }
}
