use std::{ops::Range, ptr, sync::Arc};

use codemirror_autocomplete::brackets::utf16::CloseBracketData;
use codemirror_commands::utf16::CommentTokens;
use codemirror_language::lezer::select_tags;
use codemirror_languages::{
    language::{
        HighlightTag,
        json::json_syntax_utf16,
        lezer::{
            CLOSED_BY, GROUP, ISOLATE, LANGUAGE_DATA, LanguageFacet, OPENED_BY, ParseError,
            UNIT_FOLD, UNIT_INDENT, style_tags, unit_highlight_snapshot,
        },
        python::{parse_raw_utf16, python_syntax_utf16},
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::{json_language, python_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, ChangeSpec, Compartment,
        EditorSelection, EditorState, Extension, Precedence, StateConfig, Text, TextInput,
        TransactionChanges, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn records(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/python_unit_attachment.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn tag_name(tag: &HighlightTag) -> String {
    let mut name = tag.name().to_owned();
    for modifier in tag.modifiers() {
        name.push_str(&format!(":{modifier:?}"));
    }
    name
}

fn probe(value: &'static str) -> LanguageData {
    LanguageData::default().with("probe", value)
}

fn state_for(input: TextInput<'_>, extension: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(input, EditorSelection::single(0, 0), extension)
}

#[test]
fn stock_data_and_all_ordered_node_rows_match_the_pins() {
    let row = records("metadata").next().unwrap();
    let python = python_language();
    let state = state_for(TextInput::Units(&[]), python.utf16_extension()).unwrap();
    let data = python.data_facet().read_utf16(&state.context()).unwrap();
    let data = &data[0];
    let comments = data.get::<CommentTokens>("commentTokens").unwrap();
    assert_eq!(json!(comments.line), row["line"]);
    assert_eq!(json!(comments.block), row["block"]);
    let brackets = data.get::<CloseBracketData>("closeBrackets").unwrap();
    assert_eq!(json!(brackets.brackets), row["brackets"]);
    assert_eq!(json!(brackets.string_prefixes), row["prefixes"]);
    let predicate = data.get::<fn(&[u16]) -> bool>("indentOnInput").unwrap();
    for input in row["predicates"].as_array().unwrap() {
        assert_eq!(json!(predicate(&units(&input[0]))), input[1], "{input}");
    }
    let expected = row["types"].as_array().unwrap();
    assert_eq!(python.node_types().len(), expected.len());
    for (ty, expected) in python.node_types().zip(expected) {
        let isolate = ty
            .prop(&ISOLATE)
            .and_then(|value| *value)
            .map(|value| format!("{value:?}").to_lowercase());
        let style = select_tags(ty, std::iter::empty()).map(|style| {
            (
                style.tags.iter().map(tag_name).collect::<Vec<_>>(),
                style.opaque,
                style.inherit,
            )
        });
        assert_eq!(
            json!([
                ty.term(),
                ty.name(),
                ty.is_top(),
                ty.is_error(),
                ty.is_skipped(),
                ty.is_anonymous(),
                ty.prop(&GROUP),
                isolate,
                ty.prop(&OPENED_BY),
                ty.prop(&CLOSED_BY),
                ty.prop(&UNIT_FOLD).is_some_and(Option::is_some),
                ty.prop(&UNIT_INDENT).is_some_and(Option::is_some),
                ty.data_facet().is_some(),
                style,
            ]),
            *expected,
            "term {}",
            ty.term()
        );
    }
}

fn check_services(state: &EditorState, row: &Value, facet: Option<&LanguageFacet>) {
    let step = &row["step"];
    let python = python_language();
    let syntax = python_syntax_utf16(state).unwrap().unwrap();
    let tree = syntax.tree();
    assert!(json_syntax_utf16(state).unwrap().is_none());
    assert_eq!(json!(syntax.language().name()), row["name"]);
    assert_eq!(tree.root().range(), 0..state.text().len());
    assert_eq!(syntax.text(), state.text());
    assert_eq!(state.text().to_units(), units(&row["doc"]));
    assert_eq!(json!(state.text().line_count()), row["lines"]);
    assert!(!tree.has_incremental_state());
    let node_types = tree.configured_node_types().unwrap();
    for ty in syntax.language().node_types() {
        assert!(ptr::eq(ty, node_types.get(ty.term()).unwrap()));
    }
    assert!(tree.root().node_type().unwrap().data_facet() == facet);
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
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
    assert_eq!(json!(rows), row["rows"], "tree for {step}");
    let regions: Vec<_> = python
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(span)
        .collect();
    assert_eq!(json!(regions), row["regions"]);
    for (i, point) in row["points"].as_array().unwrap().iter().enumerate() {
        let pos = at(point);
        let sides = [Assoc::Before, Assoc::After];
        let present = sides.map(|side| python.is_active_at_utf16(state, pos, side).unwrap());
        assert_eq!(
            json!(present),
            row["active"][i],
            "presence for {step} at {pos}"
        );
        let data = sides.map(|side| state.language_data_at::<&str>("probe", pos, side).unwrap());
        assert_eq!(json!(data), row["probe"][i], "data for {step} at {pos}");
    }
    assert!(
        !python
            .is_active_at_utf16(state, state.text().len() + 1, Assoc::After)
            .unwrap()
    );

    let cx = IndentContext::new(state, Default::default()).unwrap();
    for query in row["indent"].as_array().unwrap() {
        assert_eq!(
            json!(get_indentation(&cx, at(&query[0])).unwrap()),
            query[1],
            "indent for {step}: {query}"
        );
    }
    for query in row["simulated"].as_array().unwrap() {
        let pos = at(&query[0]);
        let start = state.text().line_at(pos).unwrap().range.start;
        let override_column = |line| (line == start).then_some(12_usize);
        let cx = IndentContext::new(
            state,
            IndentOptions {
                simulate_break: Some(pos),
                simulate_double_break: query[1].as_bool().unwrap(),
                override_indentation: query[2]
                    .as_bool()
                    .unwrap()
                    .then_some(&override_column as &_),
            },
        )
        .unwrap();
        assert_eq!(
            json!(get_indentation(&cx, pos).unwrap()),
            query[3],
            "simulated indent for {step}: {query}"
        );
    }
    for query in row["folds"].as_array().unwrap() {
        let line = at(&query[0][0])..at(&query[0][1]);
        assert_eq!(
            json!(foldable(state, line).map(span)),
            query[1],
            "fold for {step}: {query}"
        );
    }
    for query in row["brackets"].as_array().unwrap() {
        let side = if query[1] == -1 {
            Assoc::Before
        } else {
            Assoc::After
        };
        let hit = match_brackets(state, at(&query[0]), side, BracketConfig::default())
            .unwrap()
            .map(|hit| (span(hit.start), hit.end.map(span), hit.matched));
        assert_eq!(json!(hit), query[2], "brackets for {step}: {query}");
    }
    let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
    let range = 0..state.text().len();
    assert_eq!(
        snapshot.highlight_context(range.clone()),
        tree.highlight_context()
    );
    let mut highlights: Vec<(usize, usize, String)> = Vec::new();
    for highlight in snapshot.highlights(range).unwrap() {
        let style = highlight
            .tags
            .iter()
            .map(tag_name)
            .collect::<Vec<_>>()
            .join(" ");
        let range = highlight.range;
        if let Some(last) = highlights
            .last_mut()
            .filter(|last| last.1 == range.start && last.2 == style)
        {
            last.1 = range.end;
        } else {
            highlights.push((range.start, range.end, style));
        }
    }
    assert_eq!(
        json!(highlights),
        row["highlights"],
        "highlights for {step}"
    );
}

#[test]
fn shared_services_use_the_configured_tree_and_stored_lines() {
    let mut steps = records("service");
    let stock_row = steps.next().unwrap();
    let changed_row = steps.next().unwrap();
    let empty_data_row = steps.next().unwrap();
    let python = python_language();
    let strict = python.configure(Some(true), None);
    let json = json_language().configure(Some(true), None);
    let alternate = LanguageFacet::new(Some(probe("alternate")));
    let configured = strict
        .configure(None, Some("configured Python"))
        .with_node_props(&[
            LANGUAGE_DATA.add({
                let alternate = alternate.clone();
                move |row| row.is_top().then(|| Some(alternate.clone()))
            }),
            UNIT_FOLD.add(|row| match row.name() {
                "Body" => Some(Some(Arc::new(|node, _| {
                    let range = node.range();
                    Some(range.start + 2..range.end - 2)
                }))),
                "String" => Some(None),
                _ => None,
            }),
            UNIT_INDENT.add(|row| match row.name() {
                "Body" => Some(Some(Arc::new(|_| Some(11)))),
                "String" => Some(None),
                _ => None,
            }),
            CLOSED_BY.add(|row| (row.name() == "(").then(|| vec!["]".into()])),
            style_tags([("Comment", vec![HighlightTag::new("labelName")])]).unwrap(),
        ]);
    let empty_data =
        configured.with_node_props(&[LANGUAGE_DATA.add(|row| row.is_top().then_some(None))]);
    let slot = Compartment::new();
    let stock = state_for(
        TextInput::Units(&units(&stock_row["source"])),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&units(&stock_row["separator"]))
                .into(),
            slot.of(Extension::group([
                json.utf16_extension(),
                strict.utf16_extension().with_precedence(Precedence::High),
                strict.clone().utf16_extension(),
            ])),
            python.utf16_data(probe("stock")),
            alternate.of_utf16(probe("installed")),
        ]),
    )
    .unwrap();
    check_services(&stock, &stock_row, Some(python.data_facet()));
    let before = python_syntax_utf16(&stock).unwrap().unwrap();
    let edit = &changed_row["edit"];
    let pos = at(&edit[0]);
    let changes = ChangeSet::of(
        stock.text().len(),
        [Change::new(
            pos..at(&edit[1]),
            stock.to_text(&units(&edit[2])).unwrap(),
        )],
    )
    .unwrap();
    let edited = stock.update(&changes, None).unwrap().state;
    let edited_tree = python_syntax_utf16(&edited).unwrap().unwrap();
    assert!(!Arc::ptr_eq(&before, &edited_tree));
    assert_eq!(edited_tree.text(), edited.text());
    let mut plan = TransactionPlan::new(changes);
    plan.selection = Some(EditorSelection::single(pos, pos));
    plan.effects.push(slot.reconfigure(Extension::group([
        configured.utf16_extension(),
        strict.utf16_extension(),
        json.utf16_extension(),
    ])));
    let applied = plan.apply(&stock).unwrap();
    assert_eq!(applied.state.text(), edited.text());
    assert_eq!(
        applied.inverse.apply(applied.state.text()).unwrap(),
        *stock.text()
    );
    check_services(&applied.state, &changed_row, Some(&alternate));
    let current = python_syntax_utf16(&applied.state).unwrap().unwrap();
    let mut no_edit = TransactionPlan::new(ChangeSet::of(applied.state.text().len(), []).unwrap());
    no_edit.selection = Some(EditorSelection::single(pos + 1, pos + 1));
    let selected = no_edit.apply(&applied.state).unwrap().state;
    assert!(Arc::ptr_eq(
        &current,
        &python_syntax_utf16(&selected).unwrap().unwrap()
    ));
    let mut no_edit = TransactionPlan::new(ChangeSet::of(selected.text().len(), []).unwrap());
    no_edit
        .effects
        .push(slot.reconfigure(empty_data.utf16_extension()));
    let hidden = no_edit.apply(&selected).unwrap().state;
    check_services(&hidden, &empty_data_row, None);
    assert!(!Arc::ptr_eq(
        &current,
        &python_syntax_utf16(&hidden).unwrap().unwrap()
    ));
    assert!(Arc::ptr_eq(
        &before,
        &python_syntax_utf16(&stock).unwrap().unwrap()
    ));

    for row in steps {
        let language = if row["step"] == "recovery" {
            strict.configure(Some(false), Some(""))
        } else {
            strict.clone()
        };
        let ext = language.utf16_extension();
        let state = if let Some(lines) = row["stored"].as_array() {
            let lines: Vec<_> = lines.iter().map(units).collect();
            let refs: Vec<_> = lines.iter().map(Vec::as_slice).collect();
            let text = Text::from_lines(&refs).unwrap();
            let state = state_for(TextInput::Text(&text), ext).unwrap();
            assert_eq!(state.text(), &text);
            state
        } else {
            state_for(TextInput::Units(&units(&row["source"])), ext).unwrap()
        };
        check_services(&state, &row, Some(python.data_facet()));
    }
}

#[test]
fn configured_raw_input_keeps_original_unit_coordinates() {
    let source: Vec<_> = "s = '\\😀'\r\n".encode_utf16().collect();
    let configured = python_language().configure(Some(true), None);
    let raw = parse_raw_utf16(&source, true).unwrap();
    let tree = configured.parse_utf16(&source).unwrap();
    assert_eq!(raw.root().range(), 0..source.len());
    assert_eq!(tree.root().range(), raw.root().range());
    assert!(tree.root().node_type().unwrap().data_facet() == Some(configured.data_facet()));
    let state = state_for(TextInput::Units(&source), configured.utf16_extension()).unwrap();
    let syntax = python_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(syntax.tree().root().range(), 0..source.len() - 1);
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
fn strict_switches_use_accepted_edits_and_fail_atomically() {
    let permissive = python_language();
    let strict = permissive.configure(Some(true), None);
    let json = json_language().configure(Some(true), None);
    let extension = |name: &Value| match name.as_str().unwrap() {
        "python" => strict.utf16_extension(),
        "permissive" => permissive.utf16_extension(),
        "json" => json.utf16_extension(),
        "bare" => Extension::default(),
        _ => unreachable!(),
    };
    for row in records("switch") {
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
        let installed = extension(&row["from"]);
        let start = state_for(
            TextInput::Units(&doc),
            Extension::group([slot.of(installed.clone()), config.into()]),
        )
        .unwrap();
        let old_python = python_syntax_utf16(&start).unwrap();
        let old_json = json_syntax_utf16(&start).unwrap();
        let insert = row["insert"].is_array().then(|| units(&row["insert"]));
        let spec: Vec<_> = insert
            .as_deref()
            .map(|text| ChangeSpec {
                range: 0..doc.len(),
                insert: TextInput::Units(text),
            })
            .into_iter()
            .collect();
        let target = extension(&row["to"]);
        let prepared = start.prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&spec)),
            selection: Some(&EditorSelection::single(1, 1)),
            effects: &[slot.reconfigure(target.clone())],
            ..Default::default()
        }]);
        let actual = match prepared {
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
                    assert_eq!(applied.inverse.apply(state.text()).unwrap(), *start.text());
                    let python = python_syntax_utf16(state).unwrap();
                    let json = json_syntax_utf16(state).unwrap();
                    assert_eq!(python.is_some(), row["to"] == "python");
                    assert_eq!(json.is_some(), row["to"] == "json");
                    let tree = python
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
                    json!({"root": tree.map(|tree| tree.root().name()), "doc": state.text().to_units(),
                        "selection": state.selection().main().head()})
                }
            },
        };
        assert_eq!(actual, row["outcome"], "{row}");
        assert_eq!(start.text().to_units(), doc);
        assert_eq!(start.selection().main().head(), 0);
        assert!(slot.get(&start) == Some(&installed));
        if let Some(old) = old_python {
            assert!(Arc::ptr_eq(
                &old,
                &python_syntax_utf16(&start).unwrap().unwrap()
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
    let result = state_for(
        TextInput::Units(&units(&row["doc"])),
        strict.utf16_extension(),
    );
    assert_eq!(strict_error_offset(result.unwrap_err()), at(&row["offset"]));
}
