use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, Transaction,
    autocomplete::utf16::{CompletionSource, completion_sources_at},
    language::{
        BidiIsolateOptions, HighlightTag, LanguageData,
        lezer::{
            ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree,
            select_lr_parent_syntax_utf16, unit_bidi_isolate_marks, unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
        xml::{
            XmlUnitViewport, XmlUnitViewportError, auto_close_tags_utf16,
            utf16::{
                XmlAttrSpec, XmlElementSpec, XmlSchema, XmlValue, complete_from_schema,
                xml_schema_source,
            },
            xml_syntax_utf16,
        },
    },
    language_data::{NativeLanguage, json_language, xml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan, commands::CommentTokens,
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};

fn at(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn job_rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_utf16_job.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn text(source: &[u16]) -> Text {
    Text::from_lines(&[source]).unwrap()
}

fn editor(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        Extension::group([StateConfig::new(&[124, 124], false).into(), extension]),
    )
    .unwrap()
}

fn edit(state: &EditorState, range: Range<usize>, insert: &[u16]) -> ChangeSet {
    ChangeSet::of(state.text().len(), [Change::new(range, text(insert))]).unwrap()
}

fn empty_plan(state: &EditorState) -> TransactionPlan {
    TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap())
}

fn rows(tree: &SyntaxTree) -> Value {
    assert!(!tree.has_incremental_state());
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

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn snapshot(state: &EditorState, fixture: &Value, direct: &CompletionSource) -> Value {
    let syntax = xml_syntax_utf16(state).unwrap();
    let paint = unit_highlight_snapshot(state).unwrap();
    assert_eq!(syntax.is_some(), paint.is_some());
    let len = state.text().len();
    let paint = paint.map_or_else(Vec::new, |paint| {
        let tree_end = syntax.as_ref().unwrap().tree().root().range().end;
        assert_eq!(
            paint.highlight_context(0..tree_end).unwrap().language(),
            NativeLanguage::Xml.highlight_id()
        );
        assert_eq!(paint.highlight_context(0..len).is_some(), tree_end == len);
        paint
            .highlights(0..len)
            .unwrap()
            .map(|s| {
                assert!(s.range.end <= tree_end);
                json!([
                    s.range.start,
                    s.range.end,
                    s.tags
                        .iter()
                        .map(HighlightTag::name)
                        .collect::<Vec<_>>()
                        .join(" ")
                ])
            })
            .collect()
    });
    let marks = unit_bidi_isolate_marks(
        state,
        std::slice::from_ref(&(0..len)),
        BidiIsolateOptions {
            always_isolate: true,
            ..Default::default()
        },
    )
    .unwrap();
    let marks: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            let direction = match mark.value.bidi_direction() {
                None => "auto",
                Some(Direction::Ltr) => "ltr",
                Some(Direction::Rtl) => "rtl",
            };
            json!([mark.from, mark.to, direction])
        })
        .collect();
    let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
    let columns: Vec<_> = fixture["probes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pos| get_indentation(&cx, at(pos)).unwrap())
        .collect();
    let folds: Vec<_> = fixture["folds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| foldable(state, at(&line[0])..at(&line[1])).map(span))
        .collect();
    let brackets: Vec<_> = fixture["bracketProbes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pos| {
            match_brackets(state, at(pos), Assoc::After, BracketConfig::default())
                .unwrap()
                .map(|hit| json!([span(hit.start), hit.end.map(span), hit.matched]))
        })
        .collect();
    let parent: Vec<_> = fixture["parentProbes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pos| {
            let mut plan = empty_plan(state);
            plan.selection = Some(EditorSelection::single(at(pos), at(pos)));
            let selected = plan.apply(state).unwrap().state;
            select_lr_parent_syntax_utf16(&selected)
                .unwrap()
                .map(|plan| {
                    let selection = plan.selection.unwrap();
                    [selection.main().from(), selection.main().to()]
                })
        })
        .collect();
    let completions: Vec<_> = fixture["completionProbes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|position| {
            let position = at(position);
            let sources = completion_sources_at(state, position).unwrap();
            assert_eq!(sources.len(), usize::from(syntax.is_some()));
            // The oracle calls the schema source directly before publication.
            let source = sources.first().unwrap_or(direct);
            [false, true].map(|explicit| {
                source(state, position, explicit).unwrap().map(|result| {
                    json!([
                        result.from,
                        result.to,
                        result
                            .options
                            .iter()
                            .map(|item| item.label.as_slice())
                            .collect::<Vec<_>>()
                    ])
                })
            })
        })
        .collect();
    json!({"rows": syntax.map_or_else(|| json!([]), |s| rows(s.tree())), "paint": paint,
        "marks": marks, "columns": columns, "folds": folds, "brackets": brackets, "parent": parent,
        "completions": completions})
}

#[test]
fn exact_cutoffs_and_services_follow_only_adopted_publications() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/xml_utf16_viewport.jsonl")).unwrap();
    let lines: Vec<_> = fixture["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(units)
        .collect();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let language = xml_language().with_node_props(&[ISOLATE.add(|row| match row.name() {
        "Comment" => Some(Some(Isolation::Ltr)),
        "CloseTag" => Some(Some(Isolation::Rtl)),
        _ => None,
    })]);
    let u = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    let source = xml_schema_source(XmlSchema {
        elements: &[
            XmlElementSpec {
                name: &u("😀"),
                top: true,
                children: Some(&[&u("kid"), &u("tail")]),
                ..Default::default()
            },
            XmlElementSpec {
                name: &u("kid"),
                ..Default::default()
            },
            XmlElementSpec {
                name: &u("tail"),
                ..Default::default()
            },
        ],
        attributes: &[XmlAttrSpec {
            name: &u("a"),
            global: true,
            values: Some(&[XmlValue::Text(&u("one")), XmlValue::Text(&[0xd800])]),
            ..Default::default()
        }],
    });
    let mut state = editor(
        &doc,
        Extension::group([
            language.viewport_extension_utf16(),
            language.utf16_data(
                LanguageData::default()
                    .with("probe", "xml")
                    .with("autocomplete", source.clone()),
            ),
        ]),
    );
    let check_root = |state: &EditorState, published| {
        for pos in [0, 2, doc.len()] {
            assert_eq!(
                language
                    .is_active_at_utf16(state, pos, Assoc::After)
                    .unwrap(),
                published
            );
            let probe = state
                .language_data_at::<&str>("probe", pos, Assoc::After)
                .unwrap();
            let comments = state
                .language_data_at::<CommentTokens>("commentTokens", pos, Assoc::After)
                .unwrap();
            if published {
                assert_eq!(probe, ["xml"]);
                assert_eq!(comments[0].block, Some((u("<!--"), u("-->"))));
            } else {
                assert!(probe.is_empty());
                assert!(comments.is_empty());
            }
        }
        assert_eq!(
            language.find_regions_utf16(state).unwrap(),
            vec![0..doc.len()]
        );
    };
    let services = |state: &EditorState| snapshot(state, &fixture, &source);
    check_root(&state, false);
    assert_eq!(services(&state), fixture["before"]);
    let initial = state.clone();
    let mut worker = XmlUnitViewport::default();
    let (rounds, ready) = worker.ensure(&state, doc.len() + 1, 100).unwrap();
    assert_eq!(rounds, 0);
    assert!(ready.is_none());
    assert!(worker.ensure(&state, doc.len(), 1).unwrap().1.is_none());
    let mut retained = Vec::new();
    let mut first_ticket = None;
    let options = |state: &EditorState, pos, explicit| {
        let sources = completion_sources_at(state, pos).unwrap();
        sources[0](state, pos, explicit).unwrap().unwrap().options
    };
    let mut root_name = None;
    let mut attribute_values = None;
    let mut child_tags = None;
    for stage in fixture["stages"].as_array().unwrap() {
        let upto = at(&stage["at"]);
        let previous = services(&state);
        assert!(!worker.available(&state, upto).unwrap());
        // A lower request after an unfinished EOF request may stage the live prefix.
        let ready = (0..128)
            .find_map(|_| {
                let (used, ready) = worker.ensure(&state, upto, 1).unwrap();
                assert!(used <= 1);
                if ready.is_none() {
                    assert_eq!(used, 1);
                }
                ready
            })
            .expect("bounded XML work reaches the cutoff");
        assert_eq!(ready.text(), &doc);
        assert_eq!(ready.parsed_to(), upto);
        assert_eq!(ready.complete(), upto == doc.len());
        assert_eq!(ready.tree().root().range().end > upto, !ready.complete());
        assert_eq!(rows(ready.tree()), stage["published"]["rows"]);
        assert_eq!(
            json!([upto, upto + 1].map(|pos| worker.available(&state, pos).unwrap())),
            stage["available"]
        );
        assert!(!XmlUnitViewport::default().available(&state, upto).unwrap());
        assert_eq!(services(&state), previous);
        let mut ticket = worker.publication_plan(&state).unwrap().unwrap();
        assert!(!ticket.doc_changed());
        assert_eq!(
            ticket.annotation(Transaction::add_to_history_annotation()),
            Some(&false)
        );
        if first_ticket.is_none() {
            first_ticket = Some(ticket.clone());
        }
        ticket.selection = Some(EditorSelection::single(upto, upto));
        let published = ticket.apply(&state).unwrap().state;
        assert_eq!(published.selection().main().head(), upto);
        assert!(Arc::ptr_eq(
            &ready,
            &xml_syntax_utf16(&published).unwrap().unwrap()
        ));
        assert!(
            XmlUnitViewport::default()
                .available(&published, upto)
                .unwrap()
        );
        check_root(&published, true);
        assert_eq!(services(&published), stage["published"], "cutoff {upto}");
        // Publication can change the completion context, not the identity of
        // schema options still available in the newly adopted tree.
        let name = options(&published, 1, false);
        assert!(Arc::ptr_eq(
            &root_name.get_or_insert_with(|| name.clone())[0],
            &name[0]
        ));
        let open = options(&published, 0, true);
        assert!(!Arc::ptr_eq(&open[0], &name[0]));
        if upto >= 9 {
            let values = options(&published, 9, false);
            let prior = attribute_values.get_or_insert_with(|| values.clone());
            assert_eq!(prior.len(), values.len());
            assert!(prior.iter().zip(&*values).all(|(a, b)| Arc::ptr_eq(a, b)));
        }
        if upto >= 50 {
            // The final tree removes the speculative closer from this list.
            let tags = options(&published, 50, true);
            let tags = &tags[tags.len() - 2..];
            let prior = child_tags.get_or_insert_with(|| tags.to_vec());
            assert!(prior.iter().zip(tags).all(|(a, b)| Arc::ptr_eq(a, b)));
        }
        assert!(worker.force(&published, upto, 0).unwrap().is_none());
        retained.push((published.clone(), &stage["published"]));
        state = published;
    }
    let complete = xml_syntax_utf16(&state).unwrap().unwrap();
    let stale = first_ticket.unwrap().apply(&state).unwrap().state;
    assert!(Arc::ptr_eq(
        &complete,
        &xml_syntax_utf16(&stale).unwrap().unwrap()
    ));
    assert_eq!(services(&initial), fixture["before"]);
    for (state, expected) in retained {
        assert_eq!(services(&state), *expected);
    }
}

#[test]
fn publication_tickets_do_not_cross_revisions() {
    let source: Vec<_> = "<r>😀</r>".encode_utf16().collect();
    let stock = xml_language();
    let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "custom")));
    let marker = NodeProp::new();
    let custom = stock.with_node_props(&[
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(facet.clone()))),
        marker.add(|row| row.is_top().then_some(7)),
    ]);
    let slot = Compartment::new();
    let initial = editor(&text(&source), slot.of(stock.viewport_extension_utf16()));
    let mut worker = XmlUnitViewport::default();
    let end = source.len();
    assert!(worker.ensure(&initial, end, 100).unwrap().1.is_some());
    let ticket = worker.publication_plan(&initial).unwrap().unwrap();
    let published = ticket.clone().apply(&initial).unwrap().state;
    let equal_edit = edit(&initial, 4..5, &source[4..5]);
    assert!(!equal_edit.is_empty());
    let mut mixed = ticket.clone();
    mixed.changes = equal_edit.clone();
    let edited = mixed.apply(&published).unwrap().state;
    let resolved = initial
        .resolve_transaction(&[ticket.as_spec(), TransactionPlan::new(equal_edit).as_spec()])
        .unwrap();
    assert!(resolved.effects.is_empty());
    let replace = |state: &EditorState, extension| {
        let mut mixed = ticket.clone();
        mixed.effects.push(slot.reconfigure(extension));
        mixed.apply(state).unwrap().state
    };
    let configured = replace(&published, custom.viewport_extension_utf16());
    let detached = replace(&published, Extension::default());
    let reattached = replace(&detached, stock.viewport_extension_utf16());
    let overshadowed = replace(
        &published,
        Extension::group([
            json_language().viewport_extension_utf16(),
            stock.viewport_extension_utf16(),
        ]),
    );
    let foreign = editor(&text(&source), stock.viewport_extension_utf16());
    for state in [
        &edited,
        &configured,
        &detached,
        &reattached,
        &overshadowed,
        &foreign,
    ] {
        assert_eq!(state.text(), published.text());
        assert!(xml_syntax_utf16(state).unwrap().is_none());
        assert!(!worker.available(state, end).unwrap());
        assert!(worker.publication_plan(state).unwrap().is_none());
        let stale = ticket.clone().apply(state).unwrap().state;
        assert!(xml_syntax_utf16(&stale).unwrap().is_none());
    }
    assert!(worker.force(&detached, end, 100).unwrap().is_none());
    assert!(worker.force(&overshadowed, end, 100).unwrap().is_none());
    assert!(stock.find_regions_utf16(&detached).unwrap().is_empty());
    assert!(
        !stock
            .is_active_at_utf16(&configured, 4, Assoc::After)
            .unwrap()
    );
    let probe = |state: &EditorState| {
        state
            .language_data_at::<&str>("probe", 4, Assoc::After)
            .unwrap()
    };
    assert!(probe(&configured).is_empty());
    assert_eq!(
        custom.find_regions_utf16(&configured).unwrap(),
        vec![0..end]
    );
    let configured = worker.force(&configured, end, 100).unwrap().unwrap().state;
    assert_eq!(probe(&configured), ["custom"]);
    assert_eq!(
        xml_syntax_utf16(&configured)
            .unwrap()
            .unwrap()
            .tree()
            .root()
            .prop(&marker),
        Some(&7)
    );
    assert!(
        xml_syntax_utf16(&published)
            .unwrap()
            .unwrap()
            .tree()
            .root()
            .prop(&marker)
            .is_none()
    );
    let synchronous = replace(&published, stock.utf16_extension());
    assert!(!worker.available(&synchronous, end).unwrap());
    assert!(xml_syntax_utf16(&synchronous).unwrap().unwrap().complete());
}

#[test]
fn unread_tail_reuses_live_context_but_not_the_old_snapshot() {
    for row in job_rows().filter(|row| row["name"] == "edit") {
        let before = units(&row["before"]);
        let after = units(&row["after"]);
        let tail = at(&row["tail"]);
        let stop = at(&row["stop"]);
        let language = xml_language().configure(row["strict"].as_bool(), None);
        let initial = editor(&text(&before), language.viewport_extension_utf16());
        let mut worker = XmlUnitViewport::default();
        let (prefix_rounds, ready) = worker.ensure(&initial, stop, 100).unwrap();
        assert!(prefix_rounds > 0);
        let ready = ready.unwrap();
        let prefix = worker.force(&initial, stop, 0).unwrap().unwrap().state;
        let changed = prefix
            .update(&edit(&prefix, tail..before.len(), &after[tail..]), None)
            .unwrap()
            .state;
        assert_eq!(changed.text().to_units(), after);
        assert!(xml_syntax_utf16(&changed).unwrap().is_none());
        assert!(!worker.available(&changed, stop).unwrap());
        assert!(worker.publication_plan(&changed).unwrap().is_none());
        let (used, restaged) = worker.ensure(&changed, stop, 0).unwrap();
        let restaged = restaged.unwrap();
        assert_eq!(used, 0);
        assert!(!Arc::ptr_eq(&ready, &restaged));
        assert_eq!(restaged.text(), changed.text());
        assert_eq!(rows(restaged.tree()), row["prefix"]["rows"]);
        let (resumed, output) = worker.ensure(&changed, after.len(), 100).unwrap();
        let (cold, _) = XmlUnitViewport::default()
            .ensure(&changed, after.len(), 100)
            .unwrap();
        assert_eq!(cold, prefix_rounds + resumed);
        let output = output.unwrap();
        assert_eq!(rows(output.tree()), row["complete"]["rows"]);
        let published = worker
            .force(&changed, after.len(), 0)
            .unwrap()
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(
            &output,
            &xml_syntax_utf16(&published).unwrap().unwrap()
        ));
        assert!(Arc::ptr_eq(
            &ready,
            &xml_syntax_utf16(&prefix).unwrap().unwrap()
        ));
        assert_eq!(rows(ready.tree()), row["prefix"]["rows"]);
    }
}

#[test]
fn observed_closer_name_and_eof_prevent_tail_reuse() {
    let language = xml_language();
    let before: Vec<_> = "<r><😀>x</😀></r><tail/>".encode_utf16().collect();
    let stop = "<r><😀>x".encode_utf16().count();
    let low = stop + 3;
    assert_eq!(before[low], 0xde00);
    for (source, replacement) in [
        (&before[..], &[0xdc00][..]),
        (&before[..low + 1], &before[low..]),
    ] {
        let initial = editor(&text(source), language.viewport_extension_utf16());
        let mut worker = XmlUnitViewport::default();
        let ready = worker.ensure(&initial, stop, 100).unwrap().1.unwrap();
        // The stage does not contain the closing name. The external tokenizer already read it.
        assert_eq!(ready.tree().root().range(), 0..stop + 2);
        let changed = initial
            .update(&edit(&initial, low..low + 1, replacement), None)
            .unwrap()
            .state;
        assert!(worker.ensure(&changed, stop, 0).unwrap().1.is_none());
        let end = changed.text().len();
        let (resumed, out) = worker.ensure(&changed, end, 100).unwrap();
        let (cold, expected) = XmlUnitViewport::default()
            .ensure(&changed, end, 100)
            .unwrap();
        assert_eq!(resumed, cold);
        assert_eq!(rows(out.unwrap().tree()), rows(expected.unwrap().tree()));
    }
}

#[test]
fn strict_failure_keeps_ready_coverage_and_does_not_reject_edits() {
    let row = job_rows()
        .find(|row| row["name"] == "strict fault after pairs and lone units")
        .unwrap();
    let bad = units(&row["units"]);
    let stage = &row["stages"][1];
    let cutoff = at(&stage[0]);
    let offset = at(&row["stages"][2][1]["offset"]);
    let fault = "&broken".encode_utf16().count();
    let mut valid = bad.clone();
    valid.drain(offset..offset + fault);
    let strict = xml_language().configure(Some(true), None);
    let initial = editor(&text(&valid), strict.viewport_extension_utf16());
    let synchronous = editor(&text(&valid), strict.utf16_extension());
    let break_doc = edit(&initial, offset..offset, &bad[offset..offset + fault]);
    assert!(synchronous.update(&break_doc, None).is_err());
    let mut worker = XmlUnitViewport::default();
    let original = worker
        .force(&initial, valid.len(), 100)
        .unwrap()
        .unwrap()
        .state;
    let edited = original.update(&break_doc, None).unwrap().state;
    assert_eq!(edited.text().to_units(), bad);
    let ready = worker.ensure(&edited, cutoff, 100).unwrap().1.unwrap();
    assert_eq!(rows(ready.tree()), stage[1]["rows"]);
    let error = worker.force(&edited, bad.len(), 100).err().unwrap();
    assert!(
        matches!(error, XmlUnitViewportError::Parse(ParseError::UnexpectedToken { offset: found, .. }) if found == offset)
    );
    assert_eq!(worker.ensure(&edited, bad.len(), 0).err(), Some(error));
    assert!(worker.available(&edited, cutoff).unwrap());
    assert!(!worker.available(&edited, bad.len()).unwrap());
    assert!(xml_syntax_utf16(&edited).unwrap().is_none());
    let prefix = worker.force(&edited, cutoff, 0).unwrap().unwrap().state;
    assert!(Arc::ptr_eq(
        &ready,
        &xml_syntax_utf16(&prefix).unwrap().unwrap()
    ));
    assert_eq!(worker.force(&prefix, bad.len(), 0).err(), Some(error));
    let fixed = prefix
        .update(&edit(&prefix, offset..offset + fault, &[]), None)
        .unwrap()
        .state;
    let fixed = worker
        .force(&fixed, valid.len(), 100)
        .unwrap()
        .unwrap()
        .state;
    let expected = rows(xml_syntax_utf16(&synchronous).unwrap().unwrap().tree());
    for state in [&fixed, &original] {
        let syntax = xml_syntax_utf16(state).unwrap().unwrap();
        assert!(syntax.complete());
        assert_eq!(syntax.parsed_to(), valid.len());
        assert_eq!(rows(syntax.tree()), expected);
    }
}

#[test]
fn viewport_exposes_direct_queries_without_installing_schema_or_tag_input() {
    let source: Vec<_> = "<r".encode_utf16().collect();
    let language = xml_language();
    let viewport = editor(&text(&source), language.viewport_extension_utf16());
    let mut worker = XmlUnitViewport::default();
    let end = source.len();
    let mut plan = empty_plan(&viewport);
    plan.selection = Some(EditorSelection::single(end, end));
    let viewport = plan.clone().apply(&viewport).unwrap().state;
    let viewport = worker.force(&viewport, end, 100).unwrap().unwrap().state;
    assert!(auto_close_tags_utf16(&viewport, &[62]).unwrap().is_none());
    let synchronous = plan
        .apply(&editor(&text(&source), language.utf16_extension()))
        .unwrap()
        .state;
    assert!(
        auto_close_tags_utf16(&synchronous, &[62])
            .unwrap()
            .is_some()
    );
    assert!(completion_sources_at(&viewport, end).unwrap().is_empty());
    let query = |state| complete_from_schema(state, end, true, Default::default()).unwrap();
    let expected = query(&synchronous);
    assert!(expected.is_some());
    assert_eq!(query(&viewport), expected);
}
