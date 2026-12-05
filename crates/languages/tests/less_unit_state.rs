use std::{ops::Range, ptr, sync::Arc};

use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        HighlightTag, TagModifier,
        json::json_syntax_utf16,
        less::{less_language, less_syntax_utf16},
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree, style_tags,
            unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::json_language,
};
use codemirror_state::{
    Assoc, CharCategory, ConfigurationError, EditError, LanguageData,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Compartment, EditorSelection, EditorState,
        Extension, Precedence, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/less_unit_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn comments(tokens: &CommentTokens) -> Value {
    let (open, close) = tokens.block.as_ref().unwrap();
    json!({
        "line": tokens.line.as_ref().map(|line| String::from_utf16(line).unwrap()),
        "block": {"open": String::from_utf16(open).unwrap(), "close": String::from_utf16(close).unwrap()}
    })
}

#[test]
fn stock_unit_metadata_matches_pinned_less() {
    let reference = records().next().unwrap();
    let bare = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let data = less_language()
        .data_facet()
        .read_utf16(&bare.context())
        .unwrap();
    assert_eq!(data.len(), 1, "missing stock Less unit metadata");
    let data = &data[0];
    assert_eq!(
        comments(
            data.get::<CommentTokens>("commentTokens")
                .expect("missing stock UTF-16 Less comment tokens")
        ),
        reference["comments"]
    );
    assert_eq!(
        json!(String::from_utf16(data.get::<Vec<u16>>("wordChars").unwrap()).unwrap()),
        reference["wordChars"]
    );
    let indent = data.get::<fn(&[u16]) -> bool>("indentOnInput").unwrap();
    let prefixes: Vec<Vec<u16>> =
        serde_json::from_value(reference["indentPrefixes"].clone()).unwrap();
    assert_eq!(
        json!(prefixes.iter().map(|p| indent(p)).collect::<Vec<_>>()),
        reference["matches"]
    );
    assert!(less_syntax_utf16(&bare).unwrap().is_none());
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn nodes(tree: &SyntaxTree, marker: &NodeProp<i32>) -> Vec<Value> {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.prop(marker)
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

const SIDES: [Assoc; 2] = [Assoc::Before, Assoc::After];

fn check_metadata(state: &EditorState, row: &Value) {
    let less = less_language();
    let len = state.text().len();
    let inner = state
        .text()
        .to_units()
        .windows(2)
        .position(|pair| pair == [0xd83d, 0xde00])
        .map_or(0, |at| at + 1);
    let presence = |at| SIDES.map(|side| less.is_active_at_utf16(state, at, side).unwrap());
    assert_eq!(presence(len + 1), [false; 2]);
    assert_eq!(json!([0, inner, len].map(presence)), row["presence"]);
    assert_eq!(
        json!(
            less.find_regions_utf16(state)
                .unwrap()
                .into_iter()
                .map(span)
                .collect::<Vec<_>>()
        ),
        row["regions"]
    );
    assert_eq!(
        json!(SIDES.map(|side| {
            state
                .language_data_at::<&str>("probe", inner, side)
                .unwrap()
        })),
        row["probe"]
    );
    let all_comments = state
        .language_data_at::<CommentTokens>("commentTokens", inner, Assoc::Before)
        .unwrap();
    assert_eq!(
        json!(all_comments.iter().map(comments).collect::<Vec<_>>()),
        row["comments"]
    );
    let word_chars = state
        .language_data_at::<Vec<u16>>("wordChars", inner, Assoc::Before)
        .unwrap();
    assert_eq!(
        json!(
            word_chars
                .iter()
                .map(|word| String::from_utf16(word).unwrap())
                .collect::<Vec<_>>()
        ),
        row["wordChars"]
    );
    let categorize = state.char_categorizer(inner);
    assert_eq!(
        json!(b"@-$".map(|ch| categorize.category(&[u16::from(ch)]) == CharCategory::Word)),
        row["categories"]
    );
    assert_eq!(
        json!(
            codemirror_autocomplete::autocomplete::utf16::completion_sources_at(state, inner)
                .unwrap()
                .len()
        ),
        row["completion"]
    );
}

fn check_snapshot(state: &EditorState, row: &Value, marker: &NodeProp<i32>) {
    let syntax = less_syntax_utf16(state).unwrap().unwrap();
    assert!(json_syntax_utf16(state).unwrap().is_none());
    assert_eq!(syntax.text(), state.text());
    let tree = syntax.tree();
    let range = tree.root().range();
    assert_eq!(range, 0..state.text().len());
    let types = tree.configured_node_types().unwrap();
    for node in syntax.language().node_types() {
        assert!(ptr::eq(node, types.get(node.term()).unwrap()));
    }
    assert_eq!(json!(nodes(tree, marker)), row["nodes"]);
    check_metadata(state, row);

    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    let (folds, indents): (Vec<_>, Vec<_>) = (1..=state.text().line_count())
        .map(|n| {
            let line = state.text().line(n).unwrap().range;
            let indent = get_indentation(&context, line.start).unwrap();
            (foldable(state, line).map(span), indent)
        })
        .unzip();
    assert_eq!(json!(folds), row["folds"]);
    assert_eq!(json!(indents), row["indents"]);

    let highlights = unit_highlight_snapshot(state).unwrap().unwrap();
    assert_eq!(
        highlights.highlight_context(range.clone()),
        tree.highlight_context()
    );
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for s in highlights.highlights(range).unwrap() {
        let tags = s
            .tags
            .iter()
            .map(|tag| match (tag.name(), tag.modifiers()) {
                (name, []) => name,
                ("className", [TagModifier::Constant]) => "className.constant",
                ("variableName", [TagModifier::Special]) => "variableName.special",
                ("string", [TagModifier::Special]) => "string.special",
                _ => panic!("unexpected Less tag {tag:?}"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(last) = runs.last_mut()
            && last.1 == s.range.start
            && last.2 == tags
        {
            last.1 = s.range.end;
        } else {
            runs.push((s.range.start, s.range.end, tags));
        }
    }
    assert_eq!(json!(runs), row["highlights"]);
    for query in row["brackets"].as_array().unwrap() {
        let at = serde_json::from_value(query[0].clone()).unwrap();
        let side = if query[1] == 1 {
            Assoc::After
        } else {
            Assoc::Before
        };
        let result = match_brackets(state, at, side, BracketConfig::default()).unwrap();
        assert_eq!(
            json!(result.map(|m| (span(m.start), m.end.map(span), m.matched))),
            query[2],
            "query {query}"
        );
    }
}

#[test]
fn stock_services_use_raw_units_and_stored_lines() {
    let marker = NodeProp::new();
    for row in records().filter(|row| row["standalone"].is_object()) {
        let doc = text(&row["lines"]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            less_language().utf16_extension(),
        )
        .unwrap();
        assert_eq!(state.text(), &doc);
        check_snapshot(&state, &row["standalone"], &marker);
    }
}

#[test]
fn winning_root_can_replace_or_disable_stock_metadata() {
    let row = records().find(|row| row["configured"].is_object()).unwrap();
    let doc = text(&row["lines"]);
    let less = less_language();
    let strict = less.configure(true);
    let probe = |value: &'static str| LanguageData::default().with("probe", value);
    let alternate = LanguageFacet::new(Some(probe("alternate")));
    let marker = NodeProp::new();
    let marked = strict.with_node_props(&[
        LANGUAGE_DATA.add({
            let alternate = alternate.clone();
            move |node| node.is_top().then(|| Some(alternate.clone()))
        }),
        marker.add(|node| match node.name() {
            "StyleSheet" => Some(7),
            "Unit" => Some(8),
            _ => None,
        }),
        style_tags([("StringLiteral", vec![HighlightTag::new("labelName")])]).unwrap(),
    ]);
    let no_data =
        strict.with_node_props(&[LANGUAGE_DATA.add(|node| node.is_top().then_some(None))]);
    let strict = strict.utf16_extension();
    let json = json_language()
        .configure(Some(true), None)
        .utf16_extension();
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&[u16::from(b'|')])
                .into(),
            slot.of(Extension::group([
                json.clone(),
                strict.clone(),
                strict.clone().with_precedence(Precedence::High),
            ])),
            less.utf16_data(probe("stock")),
            alternate.of_utf16(probe("installed")),
        ]),
    )
    .unwrap();
    check_snapshot(&state, &row["stock"], &marker);
    let old = less_syntax_utf16(&state).unwrap().unwrap();
    assert!(old.tree().root().node_type().unwrap().data_facet() == Some(less.data_facet()));
    let selected = state
        .update(
            &ChangeSet::of(doc.len(), []).unwrap(),
            Some(EditorSelection::single(3, 3)),
        )
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &old,
        &less_syntax_utf16(&selected).unwrap().unwrap()
    ));

    let (from, to, insert): (usize, usize, Vec<u16>) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    let mut plan = TransactionPlan::new(
        ChangeSet::of(
            doc.len(),
            [Change::new(from..to, state.to_text(&insert).unwrap())],
        )
        .unwrap(),
    );
    plan.effects.push(slot.reconfigure(Extension::group([
        marked.utf16_extension(),
        strict.clone(),
        json.clone(),
    ])));
    let applied = plan.apply(&selected).unwrap();
    assert_eq!(applied.inverse.apply(applied.state.text()).unwrap(), doc);
    assert_eq!(
        applied.state.text().to_units()[from..=from + 1],
        [0x5c, 0xde00]
    );
    check_snapshot(&applied.state, &row["configured"], &marker);
    let syntax = less_syntax_utf16(&applied.state).unwrap().unwrap();
    assert!(syntax.tree().root().node_type().unwrap().data_facet() == Some(&alternate));

    let mut plan = TransactionPlan::new(ChangeSet::of(applied.state.text().len(), []).unwrap());
    plan.effects.push(slot.reconfigure(Extension::group([
        no_data.utf16_extension(),
        strict,
        json,
    ])));
    let cleared = plan.apply(&applied.state).unwrap().state;
    check_metadata(&cleared, &row["noData"]);
    let cleared_syntax = less_syntax_utf16(&cleared).unwrap().unwrap();
    assert!(
        cleared_syntax
            .tree()
            .root()
            .node_type()
            .unwrap()
            .data_facet()
            .is_none()
    );
    assert!(!Arc::ptr_eq(&syntax, &cleared_syntax));

    let mut detach = TransactionPlan::new(ChangeSet::of(cleared.text().len(), []).unwrap());
    detach.effects.push(slot.reconfigure(Extension::default()));
    let detached = detach.apply(&cleared).unwrap().state;
    assert!(less_syntax_utf16(&detached).unwrap().is_none());
    assert!(unit_highlight_snapshot(&detached).unwrap().is_none());
    assert!(less.find_regions_utf16(&detached).unwrap().is_empty());
    assert!(Arc::ptr_eq(
        &old,
        &less_syntax_utf16(&state).unwrap().unwrap()
    ));
    check_snapshot(&state, &row["stock"], &marker);
}

fn strict_offset(error: EditError) -> usize {
    let EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {
        offset,
        ..
    })) = error
    else {
        panic!("expected a strict syntax rejection: {error:?}");
    };
    offset
}

#[test]
fn strict_switch_parses_the_concurrent_accepted_edit_or_rejects_atomically() {
    let marker = NodeProp::new();
    let less = less_language().configure(true).utf16_extension();
    let json = json_language()
        .configure(Some(true), None)
        .utf16_extension();
    let install = |name: &Value| match name.as_str().unwrap() {
        "less" => less.clone(),
        "json" => json.clone(),
        _ => unreachable!(),
    };
    for row in records().filter(|row| row["outcome"].is_object()) {
        let before = text(&row["before"]);
        let after = text(&row["lines"]);
        let slot = Compartment::new();
        let mut config = StateConfig::default();
        if row["readState"] == true {
            config = config.with_candidate_filter(|candidate| {
                candidate.state()?;
                Ok(CandidateFilterResult::Keep)
            });
        }
        let start = EditorState::new_with_extensions(
            TextInput::Text(&before),
            EditorSelection::single(0, 0),
            Extension::group([slot.of(install(&row["from"])), config.into()]),
        )
        .unwrap();
        let old_less = less_syntax_utf16(&start).unwrap();
        let old_json = json_syntax_utf16(&start).unwrap();
        assert_eq!(old_less.is_some(), row["from"] == "less");
        assert_eq!(old_json.is_some(), row["from"] == "json");
        let changes =
            ChangeSet::of(before.len(), [Change::new(0..before.len(), after.clone())]).unwrap();
        let effects: Vec<_> = (row["from"] != row["to"])
            .then(|| slot.reconfigure(install(&row["to"])))
            .into_iter()
            .collect();
        let prepared = start.prepare_transaction(&[
            TransactionSpec {
                effects: &effects,
                ..TransactionSpec::default()
            },
            TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                selection: Some(&EditorSelection::single(1, 1)),
                ..TransactionSpec::default()
            },
        ]);
        let outcome = match prepared {
            Err(error) => json!({"phase": "prepare", "offset": strict_offset(error)}),
            Ok(candidate) => match candidate.state() {
                Err(error) => {
                    assert_eq!(candidate.apply().unwrap_err(), error);
                    json!({"phase": "state", "offset": strict_offset(error)})
                }
                Ok(state) => {
                    let state = state.clone();
                    let applied = candidate.apply().unwrap();
                    assert!(state.same_snapshot(&applied.state));
                    assert_eq!(state.text(), &after);
                    assert_eq!(state.selection().main().head(), 1);
                    assert_eq!(applied.inverse.apply(state.text()).unwrap(), before);
                    let less = less_syntax_utf16(&state).unwrap();
                    let json = json_syntax_utf16(&state).unwrap();
                    assert_eq!(less.is_some(), row["to"] == "less");
                    assert_eq!(json.is_some(), row["to"] == "json");
                    let tree = less
                        .as_ref()
                        .map(|s| s.tree())
                        .unwrap_or_else(|| json.as_ref().unwrap().tree());
                    json!({"nodes": nodes(tree, &marker)})
                }
            },
        };
        assert_eq!(outcome, row["outcome"], "{row}");
        assert_eq!(start.text(), &before);
        assert_eq!(start.selection().main().head(), 0);
        if let Some(old) = old_less {
            assert!(Arc::ptr_eq(
                &old,
                &less_syntax_utf16(&start).unwrap().unwrap()
            ));
        }
        if let Some(old) = old_json {
            assert!(Arc::ptr_eq(
                &old,
                &json_syntax_utf16(&start).unwrap().unwrap()
            ));
        }
    }

    let initial = records().last().unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text(&initial["lines"])),
        EditorSelection::single(0, 0),
        less,
    );
    assert_eq!(
        json!(strict_offset(state.unwrap_err())),
        initial["initialError"]
    );
}
