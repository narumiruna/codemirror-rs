use std::{ops::Range, ptr, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        HighlightTag, TagModifier,
        css::{CssTop, css_language, css_syntax_utf16},
        json::json_syntax_utf16,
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

const SIDES: [Assoc; 2] = [Assoc::Before, Assoc::After];

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/css_unit_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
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
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            node.range().start,
            node.range().end,
            node.prop(marker)
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn comments(tokens: CommentTokens) -> Value {
    assert!(tokens.line.is_none());
    let (open, close) = tokens.block.unwrap();
    json!({"block": {"open": String::from_utf16(&open).unwrap(), "close": String::from_utf16(&close).unwrap()}})
}

fn probe(value: &'static str) -> LanguageData {
    LanguageData::default().with("probe", value)
}

fn check_metadata(state: &EditorState, row: &Value) {
    let css = css_language();
    let len = state.text().len();
    let inner = state
        .text()
        .to_units()
        .windows(2)
        .position(|pair| pair == [0xd83d, 0xde00])
        .map_or(0, |at| at + 1);
    let presence = |at| SIDES.map(|side| css.is_active_at_utf16(state, at, side).unwrap());
    assert_eq!(presence(len + 1), [false; 2]);
    assert_eq!(json!([0, inner, len].map(presence)), row["presence"]);
    assert_eq!(
        json!(
            css.find_regions_utf16(state)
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
    assert_eq!(
        json!(
            state
                .language_data_at::<CommentTokens>("commentTokens", inner, Assoc::Before)
                .unwrap()
                .into_iter()
                .map(comments)
                .collect::<Vec<_>>()
        ),
        row["comments"]
    );
    assert_eq!(
        json!(
            state
                .language_data_at::<Vec<u16>>("wordChars", inner, Assoc::Before)
                .unwrap()
                .iter()
                .map(|units| String::from_utf16(units).unwrap())
                .collect::<Vec<_>>()
        ),
        row["wordChars"]
    );
    assert_eq!(
        json!(state.char_categorizer(inner).category(&[u16::from(b'-')]) == CharCategory::Word),
        row["hyphenIsWord"]
    );
    assert_eq!(
        json!(completion_sources_at(state, inner).unwrap().len()),
        row["completion"]
    );
}

fn check_snapshot(state: &EditorState, row: &Value, marker: &NodeProp<i32>) {
    let syntax = css_syntax_utf16(state).unwrap().unwrap();
    assert!(json_syntax_utf16(state).unwrap().is_none());
    assert_eq!(syntax.text(), state.text());
    let tree = syntax.tree();
    let types = tree.configured_node_types().unwrap();
    for node in syntax.language().node_types() {
        assert!(ptr::eq(node, types.get(node.term()).unwrap()));
    }
    assert_eq!(json!(nodes(tree, marker)), row["nodes"]);
    check_metadata(state, row);
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    let (folds, indents): (Vec<_>, Vec<_>) = (1..=state.text().line_count())
        .map(|n| {
            let range = state.text().line(n).unwrap().range;
            (
                foldable(state, range.clone()).map(span),
                get_indentation(&context, range.start).unwrap(),
            )
        })
        .unzip();
    assert_eq!(json!(folds), row["folds"]);
    assert_eq!(json!(indents), row["indents"]);
    let highlights = unit_highlight_snapshot(state).unwrap().unwrap();
    let range = tree.root().range();
    assert_eq!(
        highlights.highlight_context(range.clone()),
        tree.highlight_context()
    );
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for s in highlights.highlights(range).unwrap() {
        let tags = s
            .tags
            .iter()
            .map(|tag| match tag.modifiers() {
                [] => tag.name(),
                [TagModifier::Constant] if tag.name() == "className" => "className.constant",
                _ => panic!("unexpected CSS tag {tag:?}"),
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
            query[2]
        );
    }
}

#[test]
fn stock_metadata_and_stored_line_services_match_pinned_css() {
    let mut rows = records();
    let reference = rows.next().unwrap();
    let bare = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let css = css_language();
    let data = css.data_facet().read_utf16(&bare.context()).unwrap();
    assert_eq!(
        comments(
            data[0]
                .get::<CommentTokens>("commentTokens")
                .unwrap()
                .clone()
        ),
        reference["comments"]
    );
    assert_eq!(
        json!(String::from_utf16(data[0].get::<Vec<u16>>("wordChars").unwrap()).unwrap()),
        reference["wordChars"]
    );
    let indent = data[0].get::<fn(&[u16]) -> bool>("indentOnInput").unwrap();
    let prefixes: Vec<Vec<u16>> =
        serde_json::from_value(reference["indentPrefixes"].clone()).unwrap();
    assert_eq!(
        json!(prefixes.iter().map(|p| indent(p)).collect::<Vec<_>>()),
        reference["matches"]
    );
    assert!(css_syntax_utf16(&bare).unwrap().is_none());

    let marker = NodeProp::new();
    for row in rows.filter(|row| row["recovery"].is_object()) {
        let doc = text(&row["lines"]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            css.utf16_extension(),
        )
        .unwrap();
        assert_eq!(state.text(), &doc);
        check_snapshot(&state, &row["recovery"], &marker);
    }
}

#[test]
fn configured_css_uses_the_winning_root_and_retains_old_state() {
    let css = css_language();
    for row in records().filter(|row| row["top"].is_string()) {
        let top = match row["top"].as_str().unwrap() {
            "StyleSheet" => CssTop::Sheet,
            "Styles" => CssTop::Styles,
            _ => unreachable!(),
        };
        let doc = text(&row["lines"]);
        let strict = css.configure(Some(top), Some(true));
        let alternate = LanguageFacet::new(Some(probe("alternate")));
        let marker = NodeProp::new();
        let marked = strict.with_node_props(&[
            LANGUAGE_DATA.add({
                let alternate = alternate.clone();
                move |node| (node.term() == top.term()).then(|| Some(alternate.clone()))
            }),
            marker.add(move |node| match node.name() {
                "ColorLiteral" => Some(8),
                _ if node.term() == top.term() => Some(7),
                _ => None,
            }),
            style_tags([("StringLiteral", vec![HighlightTag::new("labelName")])]).unwrap(),
        ]);
        let no_data = strict.with_node_props(&[
            LANGUAGE_DATA.add(move |node| (node.term() == top.term()).then_some(None))
        ]);
        let slot = Compartment::new();
        let strict = strict.utf16_extension();
        let json = json_language()
            .configure(Some(true), None)
            .utf16_extension();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::default()
                    .with_line_separator(&[b'|' as u16])
                    .into(),
                slot.of(Extension::group([
                    json.clone(),
                    strict.clone(),
                    strict.clone().with_precedence(Precedence::High),
                ])),
                css.utf16_data(probe("stock")),
                alternate.of_utf16(probe("installed")),
            ]),
        )
        .unwrap();
        assert_eq!(state.text(), &doc);
        check_snapshot(&state, &row["stock"], &marker);
        let old = css_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(old.tree().root().term(), top.term());
        assert!(old.tree().root().node_type().unwrap().data_facet() == Some(css.data_facet()));
        let empty = ChangeSet::of(doc.len(), []).unwrap();
        let selected = state
            .update(&empty, Some(EditorSelection::single(3, 3)))
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(
            &old,
            &css_syntax_utf16(&selected).unwrap().unwrap()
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
        check_snapshot(&applied.state, &row["configured"], &marker);
        let syntax = css_syntax_utf16(&applied.state).unwrap().unwrap();
        assert!(syntax.tree().root().node_type().unwrap().data_facet() == Some(&alternate));
        let mut plan = TransactionPlan::new(ChangeSet::of(applied.state.text().len(), []).unwrap());
        plan.effects.push(slot.reconfigure(Extension::group([
            no_data.utf16_extension(),
            strict,
            json,
        ])));
        let cleared = plan.apply(&applied.state).unwrap().state;
        check_metadata(&cleared, &row["noData"]);
        assert!(
            css_syntax_utf16(&cleared)
                .unwrap()
                .unwrap()
                .tree()
                .root()
                .node_type()
                .unwrap()
                .data_facet()
                .is_none()
        );

        let mut detach = TransactionPlan::new(ChangeSet::of(cleared.text().len(), []).unwrap());
        detach.effects.push(slot.reconfigure(Extension::default()));
        let detached = detach.apply(&cleared).unwrap().state;
        assert!(css_syntax_utf16(&detached).unwrap().is_none());
        assert!(unit_highlight_snapshot(&detached).unwrap().is_none());
        assert!(Arc::ptr_eq(
            &old,
            &css_syntax_utf16(&state).unwrap().unwrap()
        ));
        check_snapshot(&state, &row["stock"], &marker);
    }
}

fn strict_offset(error: EditError) -> usize {
    let EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {
        offset,
        ..
    })) = error
    else {
        panic!("expected strict syntax rejection: {error:?}");
    };
    offset
}

#[test]
fn strict_edits_and_first_time_language_switches_are_atomic() {
    let marker = NodeProp::new();
    let css = css_language().configure(None, Some(true));
    let json = json_language().configure(Some(true), None);
    let install = |is_css| {
        if is_css {
            css.utf16_extension()
        } else {
            json.utf16_extension()
        }
    };
    for row in records().filter(|row| row["from"].is_string()) {
        let from_css = row["from"] == "css";
        let to_css = row["to"] == "css";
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
            Extension::group([slot.of(install(from_css)), config.into()]),
        )
        .unwrap();
        let old_css = css_syntax_utf16(&start).unwrap();
        let old_json = json_syntax_utf16(&start).unwrap();
        assert_eq!(old_css.is_some(), from_css);
        assert_eq!(old_json.is_some(), !from_css);
        let changes =
            ChangeSet::of(before.len(), [Change::new(0..before.len(), after.clone())]).unwrap();
        let effects: Vec<_> = (from_css != to_css)
            .then(|| slot.reconfigure(install(to_css)))
            .into_iter()
            .collect();
        let prepared = start.prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            effects: &effects,
            selection: Some(&EditorSelection::single(1, 1)),
            ..TransactionSpec::default()
        }]);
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
                    let css = css_syntax_utf16(&state).unwrap();
                    let json = json_syntax_utf16(&state).unwrap();
                    assert_eq!(css.is_some(), to_css);
                    assert_eq!(json.is_some(), !to_css);
                    let tree = css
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
        if let Some(old) = old_css {
            assert!(Arc::ptr_eq(
                &old,
                &css_syntax_utf16(&start).unwrap().unwrap()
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
        install(true),
    );
    assert_eq!(
        json!(strict_offset(state.unwrap_err())),
        initial["initialError"]
    );
}
