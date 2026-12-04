use std::{ops::Range, ptr, sync::Arc};

use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        HighlightTag, TagModifier,
        json::json_syntax_utf16,
        lezer::{
            CLOSED_BY, FOLD, INDENT, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeProp,
            OPENED_BY, ParseError, SyntaxTree, UNIT_FOLD, UNIT_INDENT, style_tags,
            unit_highlight_snapshot,
        },
        sass::{SassDialect, SassTop, sass_language, sass_syntax_utf16},
        utf16::{
            BracketConfig, INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, foldable,
            get_indentation, match_brackets,
        },
    },
    language_data::{NativeLanguage, json_language},
};
use codemirror_state::{
    Assoc, CharCategory, ConfigurationError, EditError, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        StateConfig, Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/sass_unit_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn string(units: &[u16]) -> String {
    String::from_utf16(units).unwrap()
}

fn comments(tokens: &CommentTokens) -> Value {
    let mut value = json!({});
    if let Some(line) = &tokens.line {
        value["line"] = json!(string(line));
    }
    if let Some((open, close)) = &tokens.block {
        value["block"] = json!({"open": string(open), "close": string(close)});
    }
    value
}

#[test]
fn stock_data_has_a_typed_utf16_default_shared_by_both_dialects() {
    let row = records().next().unwrap();
    let facet = |dialect| {
        NativeLanguage::Sass(dialect)
            .stylesheet_data_facet()
            .unwrap()
    };
    let sass = facet(SassDialect::Indented);
    assert!(sass == facet(SassDialect::Scss));
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let data = sass.read_utf16(&state.context()).unwrap();
    assert_eq!(data.len(), 1, "missing stock Sass UTF-16 metadata");
    let data = &data[0];
    assert_eq!(
        json!([comments(
            data.get::<CommentTokens>("commentTokens").unwrap()
        )]),
        row["comments"]
    );
    assert_eq!(
        json!([string(data.get::<Vec<u16>>("wordChars").unwrap())]),
        row["wordChars"]
    );
    let trigger = data.get::<fn(&[u16]) -> bool>("indentOnInput").unwrap();
    let prefixes: Vec<Vec<u16>> = serde_json::from_value(row["prefixes"].clone()).unwrap();
    assert_eq!(
        json!(prefixes.iter().map(|s| trigger(s)).collect::<Vec<_>>()),
        row["matches"]
    );
}

fn dialect(value: &Value) -> SassDialect {
    match value.as_str().unwrap() {
        "scss" => SassDialect::Scss,
        "indented" => SassDialect::Indented,
        other => panic!("unexpected dialect {other}"),
    }
}

#[test]
fn configured_row_pairs_match_both_pinned_dialects() {
    let scss = sass_language(SassDialect::Scss);
    let indented = sass_language(SassDialect::Indented);
    let changed: Vec<_> = scss
        .node_types()
        .zip(indented.node_types())
        .filter(|(scss, indented)| !ptr::eq(*scss, *indented))
        .map(|(node, _)| node.name())
        .collect();
    assert_eq!(changed, ["RuleSet", "Block"]);
    for row in records().filter(|row| row["name"] == "stock rows") {
        let language = sass_language(dialect(&row["dialect"]));
        let actual: Vec<_> = language
            .node_types()
            .map(|node| {
                let fold = node.prop(&FOLD).is_some_and(Option::is_some);
                let indent = node.prop(&INDENT).is_some_and(Option::is_some);
                assert_eq!(fold, node.prop(&UNIT_FOLD).is_some_and(Option::is_some));
                assert_eq!(indent, node.prop(&UNIT_INDENT).is_some_and(Option::is_some));
                let isolate = node.prop(&ISOLATE).and_then(|iso| {
                    iso.map(|iso| {
                        assert_eq!(iso, Isolation::Auto);
                        "auto"
                    })
                });
                json!([
                    node.term(),
                    node.name(),
                    node.is_top(),
                    node.is_skipped(),
                    node.prop(&OPENED_BY),
                    node.prop(&CLOSED_BY),
                    isolate,
                    fold,
                    indent,
                    node.data_facet() == Some(language.data_facet())
                ])
            })
            .collect();
        assert_eq!(
            actual,
            row["rows"].as_array().unwrap().as_slice(),
            "{}",
            row["dialect"]
        );
        let configured = language.configure(Some(SassTop::Styles), Some(true));
        assert!(
            language
                .node_types()
                .zip(configured.node_types())
                .all(|(left, right)| ptr::eq(left, right))
        );
    }
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn config(extension: Extension) -> Extension {
    Extension::group([
        StateConfig::default().with_line_separator(&[0x7c]).into(),
        INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
        extension,
    ])
}

fn state(doc: &Text, extension: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        config(extension),
    )
}

fn interval(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn nodes(tree: &SyntaxTree, marker: &NodeProp<i32>) -> Value {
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
            node.is_error(),
            node.prop(marker)
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn check_snapshot(state: &EditorState, row: &Value, simulation: &Value, marker: &NodeProp<i32>) {
    let syntax = sass_syntax_utf16(state).unwrap().unwrap();
    assert!(json_syntax_utf16(state).unwrap().is_none());
    assert_eq!(syntax.text(), state.text());
    let tree = syntax.tree();
    let range = tree.root().range();
    assert_eq!(range, 0..state.text().len());
    assert!(!tree.has_incremental_state());
    let types = tree.configured_node_types().unwrap();
    for node in syntax.language().node_types() {
        assert!(ptr::eq(node, types.get(node.term()).unwrap()));
    }
    assert_eq!(nodes(tree, marker), row["nodes"], "nodes");
    let scss = sass_language(SassDialect::Scss);
    let indented = sass_language(SassDialect::Indented);
    let units = state.text().to_units();
    let inner = units
        .windows(2)
        .position(|pair| pair == [0xd83d, 0xde00])
        .map_or(0, |at| at + 1);
    let presence = |at| {
        [Assoc::Before, Assoc::After].map(|side| scss.is_active_at_utf16(state, at, side).unwrap())
    };
    assert_eq!(presence(units.len() + 1), [false; 2]);
    assert_eq!(
        json!([0, inner, units.len()].map(presence)),
        row["presence"]
    );
    assert_eq!(
        json!([scss, indented].map(|lang| {
            lang.find_regions_utf16(state)
                .unwrap()
                .into_iter()
                .map(interval)
                .collect::<Vec<_>>()
        })),
        row["regions"]
    );
    let data = |key| {
        state
            .language_data_at::<Vec<u16>>(key, inner, Assoc::Before)
            .unwrap()
    };
    let all_comments = state
        .language_data_at::<CommentTokens>("commentTokens", inner, Assoc::Before)
        .unwrap();
    assert_eq!(
        json!(all_comments.iter().map(comments).collect::<Vec<_>>()),
        row["comments"]
    );
    assert_eq!(
        json!(
            data("wordChars")
                .iter()
                .map(|s| string(s))
                .collect::<Vec<_>>()
        ),
        row["wordChars"]
    );
    assert_eq!(
        json!(
            state
                .language_data_at::<&str>("probe", inner, Assoc::Before)
                .unwrap()
        ),
        row["probe"]
    );
    let category = state.char_categorizer(inner);
    assert_eq!(
        json!(b"@-$".map(|ch| category.category(&[u16::from(ch)]) == CharCategory::Word)),
        row["word"]
    );
    assert!(
        codemirror_autocomplete::autocomplete::utf16::completion_sources_at(state, inner)
            .unwrap()
            .is_empty()
    );

    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    let (folds, indents): (Vec<_>, Vec<_>) = (1..=state.text().line_count())
        .map(|n| {
            let line = state.text().line(n).unwrap().range;
            let indent = get_indentation(&context, line.start).unwrap();
            (foldable(state, line).map(interval), indent)
        })
        .unzip();
    assert_eq!(json!(folds), row["folds"], "folds");
    assert_eq!(json!(indents), row["indents"], "indents");
    let mut indent_at = Vec::new();
    for &(position, at, double) in
        &serde_json::from_value::<Vec<(usize, usize, bool)>>(simulation.clone()).unwrap()
    {
        let options = IndentOptions {
            simulate_break: Some(at),
            simulate_double_break: double,
            ..IndentOptions::default()
        };
        indent_at
            .push(get_indentation(&IndentContext::new(state, options).unwrap(), position).unwrap());
    }
    assert_eq!(json!(indent_at), row["indentAt"]);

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
                _ => panic!("unexpected Sass tag {tag:?}"),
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
    assert_eq!(json!(runs), row["highlights"], "highlights");
    for query in row["brackets"].as_array().unwrap() {
        let at = serde_json::from_value(query[0].clone()).unwrap();
        let side = if query[1] == 1 {
            Assoc::After
        } else {
            Assoc::Before
        };
        let result = match_brackets(state, at, side, BracketConfig::default()).unwrap();
        assert_eq!(
            json!(result.map(|m| (interval(m.start), m.end.map(interval), m.matched))),
            query[2],
            "bracket {query}"
        );
    }
}

#[test]
fn stock_services_on_exact_utf16_editor_lines() {
    let marker = NodeProp::new();
    for row in records().filter(|row| row["dialect"].is_string() && row["expected"].is_object()) {
        let language = sass_language(dialect(&row["dialect"]));
        let doc = text(&row["lines"]);
        let state = state(&doc, language.utf16_extension()).unwrap();
        assert_eq!(state.text(), &doc);
        assert_eq!(
            sass_syntax_utf16(&state)
                .unwrap()
                .unwrap()
                .language()
                .dialect(),
            language.dialect()
        );
        eprintln!("{}", row["name"]);
        check_snapshot(&state, &row["expected"], &row["simulation"], &marker);
    }
}

#[test]
fn unit_fold_and_indent_properties_can_override_stock_rules() {
    let row = records()
        .find(|row| row["name"] == "overridden fold and indent")
        .unwrap();
    let language = sass_language(SassDialect::Scss).with_node_props(&[
        UNIT_FOLD.add(|node| (node.name() == "Block").then_some(None)),
        UNIT_INDENT.add(|node| {
            let column = match node.name() {
                "Block" => 13,
                "Declaration" => 17,
                _ => return None,
            };
            Some(Some(Arc::new(move |_| Some(column))))
        }),
    ]);
    let state = state(&text(&row["lines"]), language.utf16_extension()).unwrap();
    check_snapshot(&state, &row["expected"], &json!([]), &NodeProp::new());
}

#[test]
fn next_mismatch_mixed_brace_and_indent_recovery() {
    let row = records()
        .find(|row| row["name"] == "mixed brace and indent recovery")
        .unwrap();
    let language = sass_language(SassDialect::Indented);
    let state = state(&text(&row["lines"]), language.utf16_extension()).unwrap();
    check_snapshot(&state, &row["expected"], &json!([]), &NodeProp::new());
}

fn replace(
    state: &EditorState,
    text: Text,
    slot: &Compartment,
    extension: Extension,
) -> TransactionPlan {
    let mut plan = TransactionPlan::new(
        ChangeSet::of(
            state.text().len(),
            [Change::new(0..state.text().len(), text)],
        )
        .unwrap(),
    );
    plan.effects.push(slot.reconfigure(extension));
    plan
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
fn configured_top_root_data_and_strict_switches_publish_atomically() {
    let row = records().last().unwrap();
    let before = text(&row["before"]);
    let after = text(&row["after"]);
    let scss = sass_language(SassDialect::Scss);
    let scss_strict = scss.configure(None, Some(true));
    let indented_strict =
        sass_language(SassDialect::Indented).configure(Some(SassTop::Styles), Some(true));
    let probe = |value: &'static str| LanguageData::default().with("probe", value);
    let alternate = LanguageFacet::new(Some(
        probe("alternate")
            .with(
                "commentTokens",
                CommentTokens {
                    line: Some(vec![0x21]),
                    block: None,
                },
            )
            .with("wordChars", vec![0x40u16]),
    ));
    let marker = NodeProp::new();
    let configured = indented_strict.with_node_props(&[
        LANGUAGE_DATA.add({
            let alternate = alternate.clone();
            move |node| (node.name() == "Styles").then(|| Some(alternate.clone()))
        }),
        marker.add(|node| match node.name() {
            "Styles" => Some(7),
            "Unit" => Some(8),
            _ => None,
        }),
        style_tags([("StringLiteral", vec![HighlightTag::new("labelName")])]).unwrap(),
    ]);
    let cleared = configured
        .with_node_props(&[LANGUAGE_DATA.add(|node| (node.name() == "Styles").then_some(None))]);
    let scss_strict = scss_strict.utf16_extension();
    let json_strict = json_language()
        .configure(Some(true), None)
        .utf16_extension();
    let slot = Compartment::new();
    let start = state(
        &before,
        Extension::group([
            slot.of(Extension::group([
                json_strict.clone(),
                scss_strict.clone(),
                scss_strict.clone().with_precedence(Precedence::High),
            ])),
            scss.utf16_data(probe("stock")),
            alternate.of_utf16(probe("installed")),
        ]),
    )
    .unwrap();
    let old = sass_syntax_utf16(&start).unwrap().unwrap();
    check_snapshot(&start, &row["stock"], &json!([]), &marker);
    let selected = start
        .update(
            &ChangeSet::of(before.len(), []).unwrap(),
            Some(EditorSelection::single(3, 3)),
        )
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &old,
        &sass_syntax_utf16(&selected).unwrap().unwrap()
    ));

    let winner = Extension::group([
        configured.utf16_extension(),
        scss_strict.clone(),
        json_strict.clone(),
    ]);
    let applied = replace(&selected, after.clone(), &slot, winner.clone())
        .apply(&selected)
        .unwrap();
    let switched = &applied.state;
    assert_eq!(applied.inverse.apply(switched.text()).unwrap(), before);
    assert_eq!(switched.text(), &after);
    let snapshot = sass_syntax_utf16(switched).unwrap().unwrap();
    assert_eq!(snapshot.language().dialect(), SassDialect::Indented);
    assert_eq!(
        nodes(&configured.parse_utf16(&after.to_units()).unwrap(), &marker),
        row["configured"]["nodes"]
    );
    check_snapshot(switched, &row["configured"], &json!([]), &marker);

    let rejected = serde_json::from_value::<Vec<u16>>(row["rejected"].clone()).unwrap();
    for (i, (edit, extension)) in [
        (Text::from_units(&rejected).unwrap(), winner),
        (after.clone(), scss_strict),
        (after.clone(), json_strict.clone()),
    ]
    .into_iter()
    .enumerate()
    {
        let plan = replace(switched, edit, &slot, extension);
        let candidate = plan.prepare(switched);
        let error = candidate.state().unwrap_err();
        assert_eq!(candidate.apply().unwrap_err(), error);
        assert_eq!(json!(strict_offset(error)), row["offsets"][i]);
        assert!(Arc::ptr_eq(
            &snapshot,
            &sass_syntax_utf16(switched).unwrap().unwrap()
        ));
        assert_eq!(switched.text(), &after);
        check_snapshot(switched, &row["configured"], &json!([]), &marker);
    }
    assert!(Arc::ptr_eq(
        &old,
        &sass_syntax_utf16(&start).unwrap().unwrap()
    ));
    let mut plan = TransactionPlan::new(ChangeSet::of(after.len(), []).unwrap());
    plan.effects
        .push(slot.reconfigure(cleared.utf16_extension()));
    let without_data = plan.apply(switched).unwrap().state;
    check_snapshot(&without_data, &row["noData"], &json!([]), &marker);
    let unrelated = replace(
        &without_data,
        Text::from_units(&[0x7b, 0x7d]).unwrap(),
        &slot,
        json_strict,
    )
    .apply(&without_data)
    .unwrap()
    .state;
    assert!(sass_syntax_utf16(&unrelated).unwrap().is_none());
    assert!(json_syntax_utf16(&unrelated).unwrap().is_some());
}
