use std::{ops::Range, ptr, sync::Arc};

use codemirror_autocomplete::autocomplete::{
    brackets::utf16::{CloseBracketData, insert_bracket},
    utf16::completion_sources_at,
};
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        HighlightTag, TagModifier,
        json::json_syntax_utf16,
        lezer::{
            CLOSED_BY, GROUP, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeProp,
            OPENED_BY, ParseError, SyntaxTree, UNIT_FOLD, UNIT_INDENT, style_tags,
            unit_highlight_snapshot,
        },
        php::{PhpLanguage, PhpTop, parse_raw_utf16, php_language, php_syntax_utf16},
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::json_language,
};
use codemirror_state::{
    Assoc, CharCategory, ConfigurationError, EditError, LanguageData,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, Compartment, EditorSelection,
        EditorState, Extension, Precedence, StateConfig, Text, TextInput, TransactionChanges,
        TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn records(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/php_unit_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn comments(tokens: &CommentTokens) -> Value {
    let decode = |units: &[u16]| String::from_utf16(units).unwrap();
    let (open, close) = tokens.block.as_ref().unwrap();
    json!({"line": tokens.line.as_deref().map(decode),
        "block": {"open": decode(open), "close": decode(close)}})
}

fn close_brackets(data: &CloseBracketData) -> Value {
    assert!(data.brackets.is_none());
    assert!(data.before.is_none());
    json!({"stringPrefixes": data.string_prefixes.iter()
        .map(|prefix| String::from_utf16(prefix).unwrap()).collect::<Vec<_>>()})
}

#[test]
fn typed_rows_and_defaults_match_the_pin() {
    let reference = records("rows").next().unwrap();
    let language = php_language();
    let rows = language
        .node_types()
        .map(|row| {
            let isolate = match row.prop(&ISOLATE) {
                Some(Some(Isolation::Auto)) => Some("auto"),
                None => None,
                other => panic!("unexpected isolation {other:?}"),
            };
            json!([
                row.term(),
                row.name(),
                row.is_top(),
                row.is_skipped(),
                row.is_anonymous(),
                row.is_error(),
                row.prop(&GROUP),
                isolate,
                row.prop(&OPENED_BY),
                row.prop(&CLOSED_BY),
                row.prop(&UNIT_INDENT).is_some(),
                row.prop(&UNIT_FOLD).is_some(),
                row.data_facet() == Some(language.data_facet())
            ])
        })
        .collect::<Vec<_>>();
    let expected = reference["rows"].as_array().unwrap();
    assert_eq!(rows.len(), expected.len());
    for (row, expected) in rows.iter().zip(expected) {
        assert_eq!(row, expected);
    }

    let bare = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    assert!(php_syntax_utf16(&bare).unwrap().is_none());
    let data = language.data_facet().read_utf16(&bare.context()).unwrap();
    assert_eq!(data.len(), 1);
    let data = &data[0];
    assert_eq!(
        comments(data.get("commentTokens").unwrap()),
        reference["comments"]
    );
    assert_eq!(
        close_brackets(data.get("closeBrackets").unwrap()),
        reference["closeBrackets"]
    );
    assert_eq!(
        String::from_utf16(data.get::<Vec<u16>>("wordChars").unwrap()).unwrap(),
        reference["wordChars"]
    );
    let indent = data.get::<fn(&[u16]) -> bool>("indentOnInput").unwrap();
    let prefixes: Vec<Vec<u16>> = serde_json::from_value(reference["prefixes"].clone()).unwrap();
    assert_eq!(
        json!(prefixes.iter().map(|p| indent(p)).collect::<Vec<_>>()),
        reference["matches"]
    );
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
    let php = php_language();
    let len = state.text().len();
    let inner = state
        .text()
        .to_units()
        .windows(2)
        .position(|pair| pair == [0xd83d, 0xde00])
        .map_or(0, |at| at + 1);
    let presence = |at| SIDES.map(|side| php.is_active_at_utf16(state, at, side).unwrap());
    assert_eq!(presence(len + 1), [false; 2]);
    assert_eq!(json!([0, inner, len].map(presence)), row["presence"]);
    assert_eq!(
        json!(
            php.find_regions_utf16(state)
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
    let brackets = state
        .language_data_at::<CloseBracketData>("closeBrackets", inner, Assoc::Before)
        .unwrap();
    assert_eq!(
        json!(brackets.iter().map(close_brackets).collect::<Vec<_>>()),
        row["closeBrackets"]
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
        json!(b"$-#".map(|ch| categorize.category(&[u16::from(ch)]) == CharCategory::Word)),
        row["categories"]
    );
    assert_eq!(
        json!(completion_sources_at(state, inner).unwrap().len()),
        row["completion"]
    );
}

fn tag_name(tag: &HighlightTag) -> &str {
    match (tag.name(), tag.modifiers()) {
        (name, []) => name,
        ("className", [TagModifier::Definition]) => "className.definition",
        ("variableName", [TagModifier::Function]) => "variableName.function",
        ("variableName", [TagModifier::Definition, TagModifier::Function]) => {
            "variableName.definition.function"
        }
        ("propertyName", [TagModifier::Function]) => "propertyName.function",
        ("propertyName", [TagModifier::Special]) => "propertyName.special",
        ("string", [TagModifier::Special]) => "string.special",
        _ => panic!("unexpected PHP tag {tag:?}"),
    }
}

fn check_snapshot(state: &EditorState, row: &Value, marker: &NodeProp<i32>, label: &str) {
    let syntax = php_syntax_utf16(state).unwrap().unwrap();
    assert!(json_syntax_utf16(state).unwrap().is_none());
    assert_eq!(syntax.text(), state.text());
    let tree = syntax.tree();
    let range = tree.root().range();
    assert_eq!(range, 0..state.text().len());
    let types = tree.configured_node_types().unwrap();
    for node in syntax.language().node_types() {
        assert!(ptr::eq(node, types.get(node.term()).unwrap()));
    }
    assert_eq!(
        json!(nodes(tree, marker)),
        row["nodes"],
        "{label} editor tree"
    );
    check_metadata(state, row);
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    let (folds, indents): (Vec<_>, Vec<_>) = (1..=state.text().line_count())
        .map(|n| {
            let line = state.text().line(n).unwrap().range;
            (
                foldable(state, line.clone()).map(span),
                get_indentation(&context, line.start).unwrap(),
            )
        })
        .unzip();
    assert_eq!(json!(folds), row["folds"], "{label} folds");
    assert_eq!(json!(indents), row["indents"], "{label} indents");
    for query in row["indentQueries"].as_array().unwrap() {
        let (at, double_break, expected): (usize, bool, Option<usize>) =
            serde_json::from_value(query.clone()).unwrap();
        let context = IndentContext::new(
            state,
            IndentOptions {
                simulate_break: Some(at),
                simulate_double_break: double_break,
                override_indentation: Some(&|from| (from == 0).then_some(4)),
            },
        )
        .unwrap();
        assert_eq!(
            get_indentation(&context, at).unwrap(),
            expected,
            "{label} simulated indent {query}"
        );
    }

    let highlights = unit_highlight_snapshot(state).unwrap().unwrap();
    assert_eq!(
        highlights.highlight_context(range.clone()),
        tree.highlight_context()
    );
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for s in highlights.highlights(range).unwrap() {
        let tags = s.tags.iter().map(tag_name).collect::<Vec<_>>().join(" ");
        if let Some(last) = runs.last_mut()
            && last.1 == s.range.start
            && last.2 == tags
        {
            last.1 = s.range.end;
        } else {
            runs.push((s.range.start, s.range.end, tags));
        }
    }
    assert_eq!(json!(runs), row["highlights"], "{label} highlights");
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
            "{label} bracket {query}"
        );
    }
}

fn top(name: &Value) -> PhpTop {
    match name.as_str().unwrap() {
        "Program" => PhpTop::Program,
        "Template" => PhpTop::Template,
        other => panic!("unexpected top {other}"),
    }
}

fn raw_result(result: Result<SyntaxTree, ParseError>, marker: &NodeProp<i32>) -> Value {
    match result {
        Ok(tree) => json!({"nodes": nodes(&tree, marker)}),
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected parse error: {error:?}"),
    }
}

fn state_for(doc: &Text, extension: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        extension,
    )
}

#[test]
fn direct_units_and_editor_snapshots_match_their_separate_sources() {
    let marker = NodeProp::new();
    for row in records("source") {
        let top = top(&row["top"]);
        let label = row["label"].as_str().unwrap();
        let raw_units: Vec<u16> = serde_json::from_value(row["rawUnits"].clone()).unwrap();
        let language = php_language().configure(Some(top), None);
        for (strict, key) in [(true, "rawStrict"), (false, "rawRecovering")] {
            let raw = parse_raw_utf16(top, &raw_units, strict);
            assert_eq!(raw_result(raw, &marker), row[key], "{label} {key}");
            let configured = language
                .configure(None, Some(strict))
                .parse_utf16(&raw_units);
            assert_eq!(
                raw_result(configured, &marker),
                row[key],
                "{label} configured {key}"
            );
        }
        let doc = text(&row["lines"]);
        let state = state_for(
            &doc,
            Extension::group([
                StateConfig::default()
                    .with_line_separator(&[u16::from(b'|')])
                    .into(),
                language.utf16_extension(),
            ]),
        )
        .unwrap();
        assert_eq!(state.text(), &doc);
        let syntax = php_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(syntax.language().top(), top);
        assert_eq!(
            nodes(syntax.tree(), &marker),
            nodes(&language.parse_utf16(&doc.to_units()).unwrap(), &marker)
        );
        check_snapshot(&state, &row["snapshot"], &marker, label);
        if let Some(repair) = row.get("repair") {
            let insert: Vec<u16> = serde_json::from_value(repair["insert"].clone()).unwrap();
            let at = doc.len();
            let edit =
                ChangeSet::of(at, [Change::new(at..at, state.to_text(&insert).unwrap())]).unwrap();
            let applied = state.update(&edit, None).unwrap();
            check_snapshot(&applied.state, &repair["snapshot"], &marker, label);
            assert!(!Arc::ptr_eq(
                &syntax,
                &php_syntax_utf16(&applied.state).unwrap().unwrap()
            ));
            let restored = applied.state.update(&applied.inverse, None).unwrap().state;
            assert_eq!(restored.text(), &doc);
            check_snapshot(&restored, &row["snapshot"], &marker, label);
        }
    }
}

#[test]
fn shared_quote_query_respects_php_prefixes_and_string_nodes() {
    for row in records("quote") {
        let language = php_language().configure(Some(top(&row["top"])), None);
        let source: Vec<u16> = serde_json::from_value(row["source"].clone()).unwrap();
        let quote: Vec<u16> = serde_json::from_value(row["quote"].clone()).unwrap();
        let at = serde_json::from_value(row["at"].clone()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(at, at),
            language.utf16_extension(),
        )
        .unwrap();
        let query = insert_bracket(&state, &quote).unwrap().map(|plan| {
            let next = plan.apply(&state).unwrap().state;
            (next.text().to_units(), next.selection().main().head())
        });
        assert_eq!(json!(query), row["result"], "{row}");
        assert_eq!(state.text().to_units(), source);
    }
}

#[test]
fn winning_root_can_replace_or_disable_stock_metadata() {
    let row = records("configured").next().unwrap();
    let doc = text(&row["lines"]);
    let php = php_language();
    let strict = php.configure(Some(PhpTop::Program), Some(true));
    let probe = |value: &'static str| LanguageData::default().with("probe", value);
    let alternate = LanguageFacet::new(Some(probe("alternate")));
    let marker = NodeProp::new();
    let marked = strict.with_node_props(&[
        LANGUAGE_DATA.add({
            let alternate = alternate.clone();
            move |row| row.is_top().then(|| Some(alternate.clone()))
        }),
        marker.add(|row| {
            if row.is_top() {
                Some(7)
            } else {
                (row.name() == "String").then_some(8)
            }
        }),
        style_tags([("String", vec![HighlightTag::new("labelName")])]).unwrap(),
    ]);
    assert!(ptr::eq(
        strict.node_types().nth(72).unwrap(),
        marked.node_types().nth(72).unwrap()
    ));
    let no_data = strict.with_node_props(&[LANGUAGE_DATA.add(|row| row.is_top().then_some(None))]);
    let strict = strict.utf16_extension();
    let template = php.utf16_extension();
    let slot = Compartment::new();
    let state = state_for(
        &doc,
        Extension::group([
            StateConfig::default()
                .with_line_separator(&[u16::from(b'|')])
                .into(),
            slot.of(Extension::group([
                template.clone(),
                strict.clone(),
                strict.clone().with_precedence(Precedence::High),
            ])),
            php.utf16_data(probe("stock")),
            alternate.of_utf16(probe("installed")),
        ]),
    )
    .unwrap();
    check_snapshot(&state, &row["stock"], &marker, "stock winning Program");
    let old = php_syntax_utf16(&state).unwrap().unwrap();
    let selected = state
        .update(
            &ChangeSet::of(doc.len(), []).unwrap(),
            Some(EditorSelection::single(3, 3)),
        )
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &old,
        &php_syntax_utf16(&selected).unwrap().unwrap()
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
        template.clone(),
    ])));
    let applied = plan.apply(&selected).unwrap();
    assert_eq!(applied.inverse.apply(applied.state.text()).unwrap(), doc);
    assert_eq!(
        applied.state.text().to_units()[from..=from + 1],
        [0x5c, 0xde00]
    );
    check_snapshot(
        &applied.state,
        &row["configured"],
        &marker,
        "configured winning Program",
    );
    let syntax = php_syntax_utf16(&applied.state).unwrap().unwrap();
    assert!(syntax.tree().root().node_type().unwrap().data_facet() == Some(&alternate));

    let mut plan = TransactionPlan::new(ChangeSet::of(applied.state.text().len(), []).unwrap());
    plan.effects.push(slot.reconfigure(Extension::group([
        no_data.utf16_extension(),
        strict,
        template,
    ])));
    let cleared = plan.apply(&applied.state).unwrap().state;
    check_metadata(&cleared, &row["noData"]);
    let cleared_syntax = php_syntax_utf16(&cleared).unwrap().unwrap();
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
    assert!(php_syntax_utf16(&detached).unwrap().is_none());
    assert!(unit_highlight_snapshot(&detached).unwrap().is_none());
    assert!(php.find_regions_utf16(&detached).unwrap().is_empty());
    assert!(Arc::ptr_eq(
        &old,
        &php_syntax_utf16(&state).unwrap().unwrap()
    ));
}

fn strict_offset(error: EditError) -> usize {
    match error {
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) => offset,
        _ => panic!("expected strict syntax rejection: {error:?}"),
    }
}

fn strict_php(top: PhpTop) -> PhpLanguage {
    php_language().configure(Some(top), Some(true))
}

#[test]
fn strict_switch_parses_the_concurrent_accepted_edit_or_rejects_atomically() {
    let marker = NodeProp::new();
    let program = strict_php(PhpTop::Program).utf16_extension();
    let template = strict_php(PhpTop::Template).utf16_extension();
    let json = json_language()
        .configure(Some(true), None)
        .utf16_extension();
    let install = |name: &Value| match name.as_str().unwrap() {
        "Program" => program.clone(),
        "Template" => template.clone(),
        "JSON" => json.clone(),
        "bare" => Extension::default(),
        other => panic!("unexpected language {other}"),
    };
    for row in records("switch") {
        let before = text(&row["before"]);
        let after = text(&row["accepted"]);
        let proposed = text(&row["proposal"]);
        let slot = Compartment::new();
        let config = StateConfig::default();
        let config = match row["hook"].as_str() {
            Some("read") => config.with_candidate_filter(|candidate| {
                candidate.state()?;
                Ok(CandidateFilterResult::Keep)
            }),
            Some("reject") => config.with_change_filter(|_, _| ChangePermission::Reject),
            Some("replace") => {
                let accepted = after.clone();
                config.with_candidate_filter(move |candidate| {
                    let mut replacement = candidate.plan().clone();
                    let len = replacement.changes.desc().length();
                    replacement.changes =
                        ChangeSet::of(len, [Change::new(0..len, accepted.clone())])?;
                    Ok(CandidateFilterResult::Replace(replacement))
                })
            }
            None => config,
            hook => panic!("unexpected filter {hook:?}"),
        };
        let start = state_for(
            &before,
            Extension::group([slot.of(install(&row["from"])), config.into()]),
        )
        .unwrap();
        let old_php = php_syntax_utf16(&start).unwrap();
        let old_json = json_syntax_utf16(&start).unwrap();
        assert_eq!(
            old_php.is_some(),
            matches!(row["from"].as_str(), Some("Template" | "Program"))
        );
        assert_eq!(old_json.is_some(), row["from"] == "JSON");
        let change = ChangeSet::of(before.len(), [Change::new(0..before.len(), proposed)]).unwrap();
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
                changes: Some(TransactionChanges::Prepared(&change)),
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
                    assert_eq!(applied.inverse.apply(state.text()).unwrap(), before);
                    let php = php_syntax_utf16(&state).unwrap();
                    let json = json_syntax_utf16(&state).unwrap();
                    assert_eq!(php.is_none(), row["to"] == "JSON");
                    assert_eq!(json.is_some(), row["to"] == "JSON");
                    let tree = if let Some(php) = &php {
                        assert_eq!(php.language().top(), top(&row["to"]));
                        php.tree()
                    } else {
                        json.as_ref().unwrap().tree()
                    };
                    json!({"nodes": nodes(tree, &marker), "head": state.selection().main().head()})
                }
            },
        };
        assert_eq!(outcome, row["outcome"], "{row}");
        assert_eq!(start.text(), &before);
        assert_eq!(start.selection().main().head(), 0);
        if let Some(old) = old_php {
            assert!(Arc::ptr_eq(
                &old,
                &php_syntax_utf16(&start).unwrap().unwrap()
            ));
        }
        if let Some(old) = old_json {
            assert!(Arc::ptr_eq(
                &old,
                &json_syntax_utf16(&start).unwrap().unwrap()
            ));
        }
    }
}

#[test]
fn strict_initial_install_rejects_invalid_input() {
    for row in records("initial") {
        let extension = strict_php(top(&row["top"])).utf16_extension();
        let error = state_for(&text(&row["lines"]), extension).unwrap_err();
        assert_eq!(json!(strict_offset(error)), row["offset"]);
    }
}
