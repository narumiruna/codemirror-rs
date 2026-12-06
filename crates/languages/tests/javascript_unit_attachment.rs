//! Run against the offline SHA-512-verified stock language and configured rows.

use std::{ops::Range, ptr, sync::Arc};

use codemirror_autocomplete::brackets::utf16::CloseBracketData;
use codemirror_commands::utf16::CommentTokens;
use codemirror_language::lezer::select_tags;
use codemirror_languages::{
    language::{
        HighlightTag,
        javascript::{JavascriptLanguage, JavascriptOptions, javascript_syntax_utf16},
        json::json_syntax_utf16,
        lezer::{
            CLOSED_BY, GROUP, ISOLATE, LANGUAGE_DATA, LanguageFacet, OPENED_BY, ParseError,
            SyntaxTree, UNIT_BRACKET_MATCHING_CONTEXT_HANDLE, UNIT_FOLD, UNIT_INDENT, style_tags,
            unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::{NativeLanguage, javascript_language, json_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, Compartment, EditorSelection,
        EditorState, Extension, Precedence, StateConfig, Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/javascript_unit_attachment.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn encode(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn tag_name(tag: &HighlightTag) -> String {
    let mut name = tag.name().to_owned();
    for modifier in tag.modifiers() {
        name.push_str(&format!(":{modifier:?}"));
    }
    name
}

fn language(dialect: &str) -> &'static JavascriptLanguage {
    javascript_language(JavascriptOptions {
        typescript: matches!(dialect, "ts" | "tsx"),
        jsx: matches!(dialect, "jsx" | "tsx"),
    })
}

fn state_for(input: TextInput<'_>, ext: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(input, EditorSelection::single(0, 0), ext)
}

#[test]
fn typed_stock_rows_and_data_match_the_pins() {
    let row = records().next().unwrap();
    assert_eq!(row["kind"], "metadata");
    let lang = language("js");
    let state = state_for(TextInput::Units(&[]), lang.utf16_extension()).unwrap();
    let data = lang.data_facet().read_utf16(&state.context()).unwrap();
    let data = &data[0];
    let brackets = data.get::<CloseBracketData>("closeBrackets").unwrap();
    assert_eq!(json!(brackets.brackets), row["closeBrackets"]);
    assert_eq!(json!(data.get::<Vec<u16>>("wordChars")), row["wordChars"]);
    let predicate = data.get::<fn(&[u16]) -> bool>("indentOnInput").unwrap();
    for input in row["predicates"].as_array().unwrap() {
        assert_eq!(json!(predicate(&units(&input[0]))), input[1], "{input}");
    }
    let types = row["types"].as_array().unwrap();
    for dialect in ["js", "ts", "jsx", "tsx"] {
        let lang = language(dialect);
        assert_eq!(lang.node_types().len(), types.len());
        for (ty, expected) in lang.node_types().zip(types) {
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
                "{dialect} term {}",
                ty.term()
            );
        }
    }
}

fn nodes(tree: &SyntaxTree) -> Value {
    let mut nodes = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error()
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

fn configured(lang: &JavascriptLanguage, alternate: &LanguageFacet) -> JavascriptLanguage {
    lang.configure(None, Some("configured JavaScript"))
        .with_node_props(&[
            LANGUAGE_DATA.add({
                let alternate = alternate.clone();
                move |row| (row.name() == "Script").then(|| Some(alternate.clone()))
            }),
            UNIT_FOLD.add(|row| match row.name() {
                "BlockComment" => Some(None),
                "ObjectExpression" => Some(Some(Arc::new(|node, _| {
                    let range = node.range();
                    Some(range.start + 1..range.end)
                }))),
                _ => None,
            }),
            UNIT_INDENT.add(|row| match row.name() {
                "BlockComment" => Some(None),
                "ObjectExpression" => Some(Some(Arc::new(|_| Some(11)))),
                _ => None,
            }),
            CLOSED_BY.add(|row| (row.name() == "(").then(|| vec!["]".into()])),
            UNIT_BRACKET_MATCHING_CONTEXT_HANDLE.add(|row| match row.name() {
                "JSXStartCloseTag" => Some(Some(Arc::new(|cx| cx.parent()))),
                _ => None,
            }),
            style_tags([
                ("BlockComment", vec![HighlightTag::new("labelName")]),
                (
                    "Property/PropertyDefinition",
                    vec![HighlightTag::new("attributeName")],
                ),
            ])
            .unwrap(),
        ])
}

#[test]
fn attached_services_match_the_stock_unit_oracle() {
    let alternate = LanguageFacet::with_utf16_default(
        None,
        Some(LanguageData::default().with(
            "commentTokens",
            CommentTokens {
                line: Some(encode("#")),
                block: None,
            },
        )),
    );
    for row in records().skip(1) {
        let name = row["name"].as_str().unwrap();
        let stock = language(row["dialect"].as_str().unwrap());
        let lang = stock.configure(row["strict"].as_bool(), None);
        let custom = row["configured"] == true;
        let lang = if custom {
            configured(&lang, &alternate)
        } else {
            lang
        };
        let lines: Vec<_> = row["stored"]
            .as_array()
            .unwrap()
            .iter()
            .map(units)
            .collect();
        let refs: Vec<_> = lines.iter().map(Vec::as_slice).collect();
        let text = Text::from_lines(&refs).unwrap();
        let state = state_for(TextInput::Text(&text), lang.utf16_extension()).unwrap();
        let syntax = javascript_syntax_utf16(&state).unwrap().unwrap();
        let tree = syntax.tree();
        assert_eq!(syntax.text(), &text);
        assert_eq!(state.text(), &text);
        assert_eq!(
            syntax.language().name(),
            if custom {
                "configured JavaScript"
            } else {
                stock.name()
            }
        );
        assert!(!tree.has_incremental_state());
        assert_eq!(tree.root().range(), 0..text.len());
        assert_eq!(
            tree.root().language_id(),
            Some(NativeLanguage::Javascript(lang.options()).highlight_id())
        );
        assert!(
            tree.root().node_type().unwrap().data_facet()
                == Some(if custom {
                    &alternate
                } else {
                    stock.data_facet()
                })
        );
        let rows = tree.configured_node_types().unwrap();
        for ty in lang.node_types() {
            assert!(ptr::eq(ty, rows.get(ty.term()).unwrap()));
        }
        assert_eq!(nodes(tree), row["nodes"], "tree: {name}");
        assert_eq!(
            nodes(&lang.parse_utf16(&text.to_units()).unwrap()),
            row["nodes"],
            "raw: {name}"
        );
        assert_eq!(
            lang.find_regions_utf16(&state).unwrap().as_slice(),
            std::slice::from_ref(&(0..text.len()))
        );

        let snapshot = unit_highlight_snapshot(&state).unwrap().unwrap();
        assert_eq!(
            snapshot.highlight_context(0..text.len()),
            tree.highlight_context()
        );
        let mut highlights: Vec<(usize, usize, String)> = Vec::new();
        for hit in snapshot.highlights(0..text.len()).unwrap() {
            let style = hit.tags.iter().map(tag_name).collect::<Vec<_>>().join(" ");
            if let Some(last) = highlights
                .last_mut()
                .filter(|last| last.1 == hit.range.start && last.2 == style)
            {
                last.1 = hit.range.end;
            } else {
                highlights.push((hit.range.start, hit.range.end, style));
            }
        }
        assert_eq!(
            json!(highlights),
            row["highlights"],
            "style coverage: {name}"
        );
        for query in row["folds"].as_array().unwrap() {
            let line = at(&query[0][0])..at(&query[0][1]);
            assert_eq!(
                json!(foldable(&state, line).map(span)),
                query[1],
                "{name} fold {query}"
            );
        }
        let cx = IndentContext::new(&state, Default::default()).unwrap();
        for query in row["indent"].as_array().unwrap() {
            assert_eq!(
                json!(get_indentation(&cx, at(&query[0])).unwrap()),
                query[1],
                "{name} indent {query}"
            );
        }
        for query in row["simulated"].as_array().unwrap() {
            let pos = at(&query[0]);
            let start = text.line_at(pos).unwrap().range.start;
            let override_column = |line| (line == start).then_some(12_usize);
            let cx = IndentContext::new(
                &state,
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
                "{name} simulated indent {query}"
            );
        }
        let mut brackets = Vec::new();
        for pos in 0..=text.len() {
            for (direction, side) in [(-1, Assoc::Before), (1, Assoc::After)] {
                if let Some(hit) =
                    match_brackets(&state, pos, side, BracketConfig::default()).unwrap()
                {
                    brackets.push(json!([
                        pos,
                        direction,
                        [span(hit.start), hit.end.map(span), hit.matched]
                    ]));
                }
            }
        }
        assert_eq!(json!(brackets), row["brackets"], "{name} brackets");
        for (i, (numeric, assoc)) in [
            (-1.0, Some(Assoc::Before)),
            (1.0, Some(Assoc::After)),
            (0.0, None),
        ]
        .into_iter()
        .enumerate()
        {
            let mut comments = Vec::<Value>::new();
            for pos in 0..=text.len() {
                if let Some(side) = assoc {
                    assert_eq!(lang.is_active_at_utf16(&state, pos, side).unwrap(), !custom);
                }
                let data = state
                    .language_data_at_with_side::<CommentTokens>("commentTokens", pos, numeric)
                    .unwrap();
                let data = json!(
                    data.iter()
                        .map(|row| (&row.line, &row.block))
                        .collect::<Vec<_>>()
                );
                if comments.last().is_none_or(|last| last[1] != data) {
                    comments.push(json!([pos, data]));
                }
            }
            assert_eq!(
                json!(comments),
                row["comments"][i],
                "{name} comments {numeric}"
            );
        }
    }
}

fn update(
    state: &EditorState,
    slot: &Compartment,
    ext: Extension,
    replacement: Option<&[u16]>,
) -> TransactionPlan {
    let change =
        replacement.map(|units| Change::new(0..state.text().len(), state.to_text(units).unwrap()));
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), change).unwrap());
    plan.selection = Some(EditorSelection::single(1, 1));
    plan.effects.push(slot.reconfigure(ext));
    plan
}

fn strict_offset(error: EditError) -> usize {
    match error {
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) => offset,
        _ => panic!("expected strict syntax error, got {error:?}"),
    }
}

#[test]
fn winning_dialect_reparses_accepted_units_and_retains_snapshots() {
    let tsx = language("tsx").configure(Some(true), None);
    let js = language("js").configure(Some(true), None);
    let json = json_language().configure(Some(true), None);
    let slot = Compartment::new();
    let original = encode(r#"["😀"]"#);
    let next = encode("/*😀*/|const v = <C>{item as T}</C>;");
    let invalid = encode("/*😀*/|const v = ;");
    let config = StateConfig::default().with_line_separator(&encode("|"));
    let start = state_for(
        TextInput::Units(&original),
        Extension::group([slot.of(json.utf16_extension()), config.into()]),
    )
    .unwrap();
    let winning = Extension::group([
        js.utf16_extension(),
        tsx.utf16_extension().with_precedence(Precedence::High),
        json.utf16_extension(),
        tsx.clone().utf16_extension(),
    ]);
    let result = update(&start, &slot, winning.clone(), Some(&next))
        .apply(&start)
        .unwrap();
    assert_eq!(
        result.inverse.apply(result.state.text()).unwrap(),
        *start.text()
    );
    assert_eq!(
        result.state.text().to_units(),
        encode("/*😀*/\nconst v = <C>{item as T}</C>;")
    );
    assert!(json_syntax_utf16(&result.state).unwrap().is_none());
    assert!(javascript_syntax_utf16(&start).unwrap().is_none());
    let syntax = javascript_syntax_utf16(&result.state).unwrap().unwrap();
    assert_eq!(syntax.language().options(), tsx.options());
    let state = result.state;
    let highlights = unit_highlight_snapshot(&state).unwrap().unwrap();
    let clip = highlights.highlights(3..4).unwrap().next().unwrap();
    assert_eq!(clip.range, 3..4); // Between the two units of the emoji.
    assert_eq!(clip.tags[0].name(), "blockComment");
    let mut split = TransactionPlan::new(
        ChangeSet::of(state.text().len(), [Change::new(3..4, Text::default())]).unwrap(),
    );
    split.selection = Some(EditorSelection::single(3, 3));
    let edited = split.apply(&state).unwrap().state;
    let edited_syntax = javascript_syntax_utf16(&edited).unwrap().unwrap();
    assert!(!Arc::ptr_eq(&syntax, &edited_syntax));
    assert_eq!(edited_syntax.text().to_units()[2..4], [0xd83d, 0x2a]);
    assert_eq!(syntax.text().to_units()[2..4], [0xd83d, 0xde00]);
    assert_eq!(
        highlights.highlights(3..4).unwrap().next().unwrap().range,
        3..4
    );

    let selection = update(&state, &slot, winning, None)
        .apply(&state)
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &syntax,
        &javascript_syntax_utf16(&selection).unwrap().unwrap()
    ));
    let error = update(&state, &slot, tsx.utf16_extension(), Some(&invalid))
        .apply(&state)
        .unwrap_err();
    assert_eq!(strict_offset(error), 17);
    let error = update(&state, &slot, js.utf16_extension(), None)
        .apply(&state)
        .unwrap_err();
    assert_eq!(strict_offset(error), 17);
    assert!(Arc::ptr_eq(
        &syntax,
        &javascript_syntax_utf16(&state).unwrap().unwrap()
    ));

    let rootless = tsx.with_node_props(&[LANGUAGE_DATA.add(|row| row.is_top().then_some(None))]);
    let no_data = update(&state, &slot, rootless.utf16_extension(), None)
        .apply(&state)
        .unwrap()
        .state;
    assert!(
        no_data
            .language_data_at::<CommentTokens>("commentTokens", 19, Assoc::After)
            .unwrap()
            .is_empty()
    );
    assert!(!tsx.is_active_at_utf16(&no_data, 19, Assoc::After).unwrap());
    assert!(javascript_syntax_utf16(&no_data).unwrap().is_some());

    let lost = update(&state, &slot, Extension::default(), Some(&invalid))
        .apply(&state)
        .unwrap()
        .state;
    assert!(javascript_syntax_utf16(&lost).unwrap().is_none());
    assert!(unit_highlight_snapshot(&lost).unwrap().is_none());
    assert!(Arc::ptr_eq(
        &syntax,
        &javascript_syntax_utf16(&state).unwrap().unwrap()
    ));
}

#[test]
fn filters_and_limits_do_not_publish_rejected_syntax() {
    let strict = language("ts").configure(Some(true), None);
    let slot = Compartment::new();
    let installed = json_language()
        .configure(Some(true), None)
        .utf16_extension();
    let source = encode("[]");
    let invalid = encode("/*😀*/ const v = ;");
    for (config, succeeds) in [
        (
            StateConfig::default().with_change_filter(|_, _| ChangePermission::Reject),
            true,
        ),
        (
            StateConfig::default().with_candidate_filter(|candidate| {
                candidate.state()?;
                Ok(CandidateFilterResult::Keep)
            }),
            false,
        ),
    ] {
        let start = state_for(
            TextInput::Units(&source),
            Extension::group([slot.of(installed.clone()), config.into()]),
        )
        .unwrap();
        let old = json_syntax_utf16(&start).unwrap().unwrap();
        let plan = update(&start, &slot, strict.utf16_extension(), Some(&invalid));
        let result = start
            .prepare_transaction(&[plan.as_spec()])
            .and_then(|prepared| prepared.apply());
        if succeeds {
            let state = result.unwrap().state;
            assert_eq!(state.text().to_units(), source);
            assert!(javascript_syntax_utf16(&state).unwrap().is_some());
        } else {
            assert_eq!(strict_offset(result.unwrap_err()), 17);
        }
        assert!(Arc::ptr_eq(
            &old,
            &json_syntax_utf16(&start).unwrap().unwrap()
        ));
        assert!(slot.get(&start) == Some(&installed));
    }
    let invalid = vec![0x20; (1 << 20) + 1];
    assert!(matches!(
        state_for(TextInput::Units(&invalid), language("js").utf16_extension()),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::LimitExceeded { offset: 0 }
        )))
    ))
}
