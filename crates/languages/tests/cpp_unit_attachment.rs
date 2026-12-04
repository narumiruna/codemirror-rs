use std::{ops::Range, ptr, sync::Arc};

use codemirror_autocomplete::brackets::utf16::CloseBracketData;
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        HighlightTag, TagModifier,
        cpp::cpp_syntax_utf16,
        json::json_syntax_utf16,
        lezer::{
            CLOSED_BY, LANGUAGE_DATA, LanguageFacet, ParseError, UNIT_FOLD, UNIT_INDENT,
            style_tags, unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::{cpp_language, json_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, ChangeSpec, Compartment,
        EditorSelection, EditorState, Extension, Precedence, StateConfig, TextInput,
        TransactionChanges, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn records(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/cpp_unit_attachment.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn probe(value: &'static str) -> LanguageData {
    LanguageData::default().with("probe", value)
}

#[test]
fn stock_data_and_terms_match_the_pin() {
    let row = records("metadata").next().unwrap();
    let cpp = cpp_language();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        cpp.utf16_extension(),
    )
    .unwrap();
    let comments = state
        .language_data_at::<CommentTokens>("commentTokens", 0, Assoc::After)
        .unwrap();
    assert_eq!(comments.len(), 1);
    let comments = &comments[0];
    assert_eq!(json!(comments.line), row["line"]);
    assert_eq!(json!(comments.block), row["block"]);
    let brackets = state
        .language_data_at::<CloseBracketData>("closeBrackets", 0, Assoc::After)
        .unwrap();
    assert_eq!(brackets.len(), 1);
    let brackets = &brackets[0];
    assert_eq!(json!(brackets.string_prefixes), row["prefixes"]);
    assert_eq!(brackets.brackets, None);
    let indent = state
        .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", 0, Assoc::After)
        .unwrap();
    assert_eq!(indent.len(), 1);
    let indent = indent[0];
    for predicate in row["predicates"].as_array().unwrap() {
        assert_eq!(json!(indent(&units(&predicate[0]))), predicate[1]);
    }
    let fold_terms: Vec<_> = cpp
        .node_types()
        .filter(|row| row.prop(&UNIT_FOLD).is_some_and(Option::is_some))
        .map(|row| row.term())
        .collect();
    let indent_terms: Vec<_> = cpp
        .node_types()
        .filter(|row| row.prop(&UNIT_INDENT).is_some_and(Option::is_some))
        .map(|row| row.term())
        .collect();
    assert_eq!(json!(fold_terms), row["foldTerms"]);
    assert_eq!(json!(indent_terms), row["indentTerms"]);
}

fn check_services(state: &EditorState, row: &Value, data_facet: &LanguageFacet) {
    let cpp = cpp_language();
    assert!(json_syntax_utf16(state).unwrap().is_none());
    let syntax = cpp_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(json!(syntax.language().name()), row["name"]);
    assert_eq!(syntax.tree().root().range(), 0..state.text().len());
    assert!(!syntax.tree().has_incremental_state());
    assert_eq!(syntax.text(), state.text());
    assert_eq!(state.text().to_units(), units(&row["doc"]));
    assert_eq!(json!(state.text().line_count()), row["lines"]);
    let types = syntax.tree().configured_node_types().unwrap();
    for node_type in syntax.language().node_types() {
        assert!(ptr::eq(node_type, types.get(node_type.term()).unwrap()));
    }
    assert!(syntax.tree().root().node_type().unwrap().data_facet() == Some(data_facet));
    let mut rows = Vec::new();
    let mut pending = vec![(0, syntax.tree().root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error()
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    assert_eq!(json!(rows), row["rows"]);
    let regions: Vec<_> = cpp
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(span)
        .collect();
    assert_eq!(json!(regions), row["regions"]);
    for (i, point) in row["points"].as_array().unwrap().iter().enumerate() {
        let at = index(point);
        let sides = [Assoc::Before, Assoc::After];
        let present = sides.map(|side| cpp.is_active_at_utf16(state, at, side).unwrap());
        assert_eq!(json!(present), row["active"][i]);
        let data = sides.map(|side| state.language_data_at::<&str>("probe", at, side).unwrap());
        assert_eq!(json!(data), row["probe"][i]);
    }
    assert!(
        !cpp.is_active_at_utf16(state, state.text().len() + 1, Assoc::After)
            .unwrap()
    );

    for query in row["folds"].as_array().unwrap() {
        let line = index(&query[0][0])..index(&query[0][1]);
        assert_eq!(
            json!(foldable(state, line).map(span)),
            query[1],
            "fold {query}"
        );
    }
    let cx = IndentContext::new(state, Default::default()).unwrap();
    let indent = row["indent"].as_array().unwrap();
    assert_eq!(indent.len(), state.text().len() + 1);
    for (at, expected) in indent.iter().enumerate() {
        assert_eq!(
            json!(get_indentation(&cx, at).unwrap()),
            *expected,
            "indent at {at}"
        );
    }
    for query in row["simulateIndent"].as_array().unwrap() {
        let at = index(&query[0]);
        let simulated = IndentContext::new(
            state,
            IndentOptions {
                simulate_break: Some(at),
                simulate_double_break: query[1].as_bool().unwrap(),
                ..IndentOptions::default()
            },
        )
        .unwrap();
        assert_eq!(
            json!(get_indentation(&simulated, at).unwrap()),
            query[2],
            "simulated indent {query}"
        );
    }
    for query in row["brackets"].as_array().unwrap() {
        let side = if query[1] == -1 {
            Assoc::Before
        } else {
            Assoc::After
        };
        let hit = match_brackets(state, index(&query[0]), side, BracketConfig::default())
            .unwrap()
            .map(|hit| (span(hit.start), hit.end.map(span), hit.matched));
        assert_eq!(json!(hit), query[2], "brackets {query}");
    }
    let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
    let range = 0..state.text().len();
    assert_eq!(
        snapshot.highlight_context(range.clone()),
        syntax.tree().highlight_context()
    );
    let highlights: Vec<_> = snapshot
        .highlights(range)
        .unwrap()
        .map(|s| {
            let mut names = s
                .tags
                .iter()
                .map(|tag| {
                    let mut name = tag.name().to_owned();
                    for modifier in tag.modifiers() {
                        name.push('.');
                        name.push_str(match modifier {
                            TagModifier::Definition => "definition",
                            TagModifier::Constant => "constant",
                            TagModifier::Function => "function",
                            TagModifier::Standard => "standard",
                            TagModifier::Local => "local",
                            TagModifier::Special => "special",
                        });
                    }
                    name
                })
                .collect::<Vec<_>>();
            names.sort_unstable();
            json!([s.range.start, s.range.end, names.join(" ")])
        })
        .collect();
    assert_eq!(json!(highlights), row["highlights"]);
    // A highlight can start or end between the two units of a pair.
    let pair = index(&row["points"][1]);
    let clipped: Vec<_> = snapshot
        .highlights(pair..pair + 1)
        .unwrap()
        .map(|s| span(s.range))
        .collect();
    assert_eq!(clipped, [[pair, pair + 1]]);
}

#[test]
fn synchronous_services_use_the_active_configured_rows() {
    let mut steps = records("service");
    let stock_row = steps.next().unwrap();
    let configured_row = steps.next().unwrap();
    let recovered_row = steps.next().unwrap();
    let cpp = cpp_language();
    let strict = cpp.configure(Some(true), None);
    let json = json_language().configure(Some(true), None);
    let alternate = LanguageFacet::new(Some(probe("alternate")));
    let configured = strict
        .configure(None, Some("configured C++"))
        .with_node_props(&[
            LANGUAGE_DATA.add({
                let alternate = alternate.clone();
                move |row| row.is_top().then(|| Some(alternate.clone()))
            }),
            UNIT_FOLD.add(|row| match row.name() {
                "CompoundStatement" => Some(Some(Arc::new(|node, _| {
                    let range = node.range();
                    Some(range.start + 2..range.end - 1)
                }))),
                "BlockComment" => Some(None),
                _ => None,
            }),
            UNIT_INDENT.add(|row| match row.name() {
                "CompoundStatement" => Some(Some(Arc::new(|_| Some(11)))),
                "BlockComment" => Some(None),
                _ => None,
            }),
            CLOSED_BY.add(|row| (row.name() == "(").then(|| vec!["]".into()])),
            style_tags([("String", vec![HighlightTag::new("labelName")])]).unwrap(),
        ]);
    let slot = Compartment::new();
    let stock = EditorState::new_with_extensions(
        TextInput::Units(&units(&stock_row["source"])),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&[u16::from(b'|')])
                .into(),
            slot.of(Extension::group([
                json.utf16_extension(),
                strict.utf16_extension().with_precedence(Precedence::High),
                strict.clone().utf16_extension(),
            ])),
            cpp.utf16_data(probe("stock")),
            alternate.of_utf16(probe("installed")),
        ]),
    )
    .unwrap();
    check_services(&stock, &stock_row, cpp.data_facet());
    let old = cpp_syntax_utf16(&stock).unwrap().unwrap();
    let edit = &configured_row["edit"];
    let at = index(&edit[0]);
    let changes = ChangeSet::of(
        stock.text().len(),
        [Change::new(
            at..index(&edit[1]),
            stock.to_text(&units(&edit[2])).unwrap(),
        )],
    )
    .unwrap();
    // An edit alone reparses, even without a configuration change.
    let edited = stock.update(&changes, None).unwrap().state;
    let edited_syntax = cpp_syntax_utf16(&edited).unwrap().unwrap();
    assert!(!Arc::ptr_eq(&old, &edited_syntax));
    assert_eq!(edited_syntax.text(), edited.text());
    let mut plan = TransactionPlan::new(changes);
    plan.selection = Some(EditorSelection::single(at, at));
    plan.effects.push(slot.reconfigure(Extension::group([
        configured.utf16_extension(),
        strict.utf16_extension(),
        json.utf16_extension(),
    ])));
    let applied = plan.apply(&stock).unwrap();
    assert_eq!(applied.state.text(), edited.text());
    check_services(&applied.state, &configured_row, &alternate);
    assert!(
        applied
            .state
            .language_data_at::<CommentTokens>("commentTokens", at, Assoc::After)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        applied.inverse.apply(applied.state.text()).unwrap(),
        *stock.text()
    );

    let syntax = cpp_syntax_utf16(&applied.state).unwrap().unwrap();
    let selected = applied
        .state
        .update(
            &ChangeSet::of(applied.state.text().len(), []).unwrap(),
            Some(EditorSelection::single(at + 1, at + 1)),
        )
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &syntax,
        &cpp_syntax_utf16(&selected).unwrap().unwrap()
    ));
    assert!(Arc::ptr_eq(
        &old,
        &cpp_syntax_utf16(&stock).unwrap().unwrap()
    ));
    check_services(&stock, &stock_row, cpp.data_facet());

    let recovered = EditorState::new_with_extensions(
        TextInput::Units(&units(&recovered_row["source"])),
        EditorSelection::single(0, 0),
        cpp.utf16_extension(),
    )
    .unwrap();
    check_services(&recovered, &recovered_row, cpp.data_facet());
}

fn strict_error_offset(error: EditError) -> usize {
    match error {
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) => offset,
        _ => panic!("expected a strict syntax error, got {error:?}"),
    }
}

#[test]
fn strict_switches_and_rollback_use_accepted_edits() {
    let cpp = cpp_language().configure(Some(true), None);
    let json = json_language().configure(Some(true), None);
    let extension = |name: &str| match name {
        "cpp" => cpp.utf16_extension(),
        "json" => json.utf16_extension(),
        "bare" => Extension::default(),
        _ => unreachable!(),
    };
    for row in records("switch") {
        let from = row["from"].as_str().unwrap();
        let to = row["to"].as_str().unwrap();
        let slot = Compartment::new();
        let config = match row["hook"].as_str() {
            Some("reject-change") => {
                StateConfig::default().with_change_filter(|_, _| ChangePermission::Reject)
            }
            Some("read-state") => StateConfig::default().with_candidate_filter(|candidate| {
                candidate.state()?;
                Ok(CandidateFilterResult::Keep)
            }),
            None => StateConfig::default(),
            _ => unreachable!(),
        };
        let doc = units(&row["start"]);
        let installed = extension(from);
        let start = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            Extension::group([slot.of(installed.clone()), config.into()]),
        )
        .unwrap();
        let old_cpp = cpp_syntax_utf16(&start).unwrap();
        let old_json = json_syntax_utf16(&start).unwrap();
        assert_eq!(old_cpp.is_some(), from == "cpp");
        assert_eq!(old_json.is_some(), from == "json");
        let insert = row["insert"].is_array().then(|| units(&row["insert"]));
        let spec: Vec<_> = insert
            .as_deref()
            .map(|text| ChangeSpec {
                range: 0..doc.len(),
                insert: TextInput::Units(text),
            })
            .into_iter()
            .collect();
        let target = extension(to);
        let prepared = start.prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&spec)),
            selection: Some(&EditorSelection::single(1, 1)),
            effects: &[slot.reconfigure(target.clone())],
            ..TransactionSpec::default()
        }]);
        let outcome = match prepared {
            Err(error) => json!({"phase": "prepare", "offset": strict_error_offset(error)}),
            Ok(candidate) => match candidate.state() {
                Err(error) => {
                    assert_eq!(candidate.apply().unwrap_err(), error);
                    json!({"phase": "state", "offset": strict_error_offset(error)})
                }
                Ok(resolved) => {
                    let resolved = resolved.clone();
                    let applied = candidate.apply().unwrap();
                    let state = &applied.state;
                    assert!(resolved.same_snapshot(state));
                    assert!(slot.get(state) == Some(&target));
                    assert_eq!(state.selection().main().head(), 1);
                    assert_eq!(applied.inverse.apply(state.text()).unwrap(), *start.text());
                    let cpp = cpp_syntax_utf16(state).unwrap();
                    let json = json_syntax_utf16(state).unwrap();
                    assert_eq!(cpp.is_some(), to == "cpp");
                    assert_eq!(json.is_some(), to == "json");
                    let tree = cpp
                        .as_ref()
                        .map(|s| s.tree())
                        .or_else(|| json.as_ref().map(|s| s.tree()));
                    assert_eq!(
                        unit_highlight_snapshot(state).unwrap().is_some(),
                        tree.is_some()
                    );
                    if let Some(tree) = tree {
                        assert_eq!(tree.root().range(), 0..state.text().len());
                    }
                    json!({"root": tree.map(|tree| tree.root().name()), "doc": state.text().to_units()})
                }
            },
        };
        assert_eq!(outcome, row["outcome"], "{row}");
        assert_eq!(start.text().to_units(), doc);
        assert_eq!(start.selection().main().head(), 0);
        assert!(slot.get(&start) == Some(&installed));
        if let Some(old) = old_cpp {
            assert!(Arc::ptr_eq(
                &old,
                &cpp_syntax_utf16(&start).unwrap().unwrap()
            ));
        }
        if let Some(old) = old_json {
            assert!(Arc::ptr_eq(
                &old,
                &json_syntax_utf16(&start).unwrap().unwrap()
            ));
        }
    }
    let row = records("initial-error").next().unwrap();
    let result = EditorState::new_with_extensions(
        TextInput::Units(&units(&row["doc"])),
        EditorSelection::single(0, 0),
        cpp.utf16_extension(),
    );
    assert_eq!(
        strict_error_offset(result.unwrap_err()),
        index(&row["offset"])
    );
}
