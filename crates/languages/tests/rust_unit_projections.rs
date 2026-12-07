use codemirror_languages::{
    language::{
        lezer::{ParseError, SyntaxTree},
        rust::{parse_raw_utf16, rust_syntax_utf16},
        utf16::{
            INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, foldable, get_indentation,
        },
    },
    language_data::rust_language,
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, TextInput},
};
use serde_json::{Value, json};

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/rust_unit_projections.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn nodes(tree: &SyntaxTree) -> Value {
    let mut pending = vec![(0, tree.root())];
    let mut nodes = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let bounds = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            bounds.start,
            bounds.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

fn raw_snapshot(tree: Result<SyntaxTree, ParseError>) -> Value {
    match tree {
        Ok(tree) => nodes(&tree),
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected parser error: {error:?}"),
    }
}

fn check_raw(input: &[u16], expected: &Value, name: &str) {
    for (mode, strict) in [true, false].into_iter().enumerate() {
        let bare = raw_snapshot(parse_raw_utf16(input, strict));
        let configured = raw_snapshot(
            rust_language()
                .configure(Some(strict), None)
                .parse_utf16(input),
        );
        assert_eq!(bare, expected[mode], "{name}: bare strict={strict}");
        assert_eq!(configured, bare, "{name}: configured strict={strict}");
    }
}

fn check_logical(state: &EditorState, expected: &Value, name: &str) {
    assert_eq!(state.text().to_units(), units(&expected["units"]), "{name}");
    let syntax = rust_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(nodes(syntax.tree()), expected["nodes"], "{name}");
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    let lines: Vec<_> = (1..=state.text().line_count())
        .map(|number| {
            let range = state.text().line(number).unwrap().range;
            let fold = foldable(state, range.clone()).map(|r| [r.start, r.end]);
            json!([
                range.start,
                range.end,
                fold,
                get_indentation(&context, range.start).unwrap()
            ])
        })
        .collect();
    assert_eq!(json!(lines), expected["lines"], "{name}: folds and indent");
    for probe in expected["indentation"].as_array().unwrap() {
        let at = index(&probe[0]);
        for (i, double) in [false, true].into_iter().enumerate() {
            let context = IndentContext::new(
                state,
                IndentOptions {
                    simulate_break: Some(at),
                    simulate_double_break: double,
                    ..IndentOptions::default()
                },
            )
            .unwrap();
            assert_eq!(
                json!(get_indentation(&context, at).unwrap()),
                probe[i + 1],
                "{name}: simulated break at {at}, double={double}"
            );
        }
    }
}

#[test]
fn rust_raw_and_logical_right_side_keep_exact_units() {
    for row in records().filter(|row| row["kind"] == "edit") {
        let name = row["name"].as_str().unwrap();
        let source = units(&row["source"]);
        let mut config = StateConfig::default();
        if let Some(separator) = row["separator"].as_str() {
            config = config.with_line_separator(&separator.encode_utf16().collect::<Vec<_>>());
        }
        let before = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            Extension::group([
                config.into(),
                rust_language().utf16_extension(),
                INDENT_UNIT.of(IndentStyle::parse("\t").unwrap()),
            ]),
        )
        .unwrap();
        let edit = &row["edit"];
        let insert = units(&edit[2]);
        let range = index(&edit[0])..index(&edit[1]);
        let changes = ChangeSet::of(
            before.text().len(),
            [Change::new(range, before.to_text(&insert).unwrap())],
        )
        .unwrap();
        let right = before.update(&changes, None).unwrap().state;
        let raw_at = index(&row["rawEdit"]);
        let mut raw_right = source.clone();
        raw_right.splice(raw_at..raw_at + 1, insert);
        check_logical(&right, &row["after"], name);
        check_logical(&before, &row["before"], name);
        check_raw(&source, &row["rawBefore"], name);
        check_raw(&raw_right, &row["rawAfter"], name);
    }
}

#[test]
fn byte_jobs_publish_the_pinned_missing_closer_tree_in_original_bytes() {
    use codemirror_languages::language_data::{NativeLanguage, viewport::LrViewportExt};
    use codemirror_state::{EditorState as ByteState, Text};
    use codemirror_view::view::EditorView;

    let row = records()
        .find(|row| row["kind"] == "missing-closer-witness")
        .unwrap();
    let source = String::from_utf16(&units(&row["source"])).unwrap();
    let parser = rust_language();
    // Raw input keeps CRLF. Its node boundaries need not match editor lines.
    let raw = &row["raw"];
    let bytes = |at: &Value| {
        let units = source.encode_utf16().take(index(at)).collect::<Vec<_>>();
        String::from_utf16(&units)
            .expect("scalar boundary in this fixture")
            .len()
    };
    let expected: Vec<_> = raw[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| json!([r[0], r[1], r[2], bytes(&r[3]), bytes(&r[4])]))
        .collect();
    assert_eq!(nodes(&parser.parse(&source).unwrap()), json!(expected));
    assert!(matches!(parser.configure(Some(true), None).parse(&source),
        Err(ParseError::UnexpectedToken { offset, .. }) if offset == bytes(&raw[0]["offset"])));
    let mut job = parser.parse_job(Text::new(&source));
    let stages = row["byteStages"].as_array().unwrap();
    for stage in stages {
        let cut = index(&stage["cut"]);
        let output = job.advance(cut, 1_000).unwrap().output.unwrap();
        assert_eq!(nodes(&output.tree), stage["nodes"], "byte cutoff {cut}");
        assert_eq!(output.complete, cut == source.len());
    }
    let mut strict = parser
        .configure(Some(true), None)
        .parse_job(Text::new(&source));
    assert!(
        matches!(strict.advance(source.len(), 1_000), Err(ParseError::UnexpectedToken { offset, .. }) if offset == index(&row["byteStrict"]))
    );
    let state = ByteState::with_extensions(&source, parser.viewport_extension()).unwrap();
    let mut view = EditorView::<()>::new(state);
    assert!(
        view.force_lr_parsing(NativeLanguage::Rust, source.len(), 1_000)
            .unwrap()
    );
    let published = view
        .lr_syntax_tree(NativeLanguage::Rust, source.len())
        .unwrap();
    assert_eq!(nodes(&published.tree), stages.last().unwrap()["nodes"]);
}

#[test]
fn rust_missing_lifetime_closer_preserves_the_field_and_following_function() {
    let row = records()
        .find(|row| row["kind"] == "missing-closer-witness")
        .unwrap();
    let raw = units(&row["source"]);
    check_raw(&raw, &row["raw"], "missing lifetime closer");
    // Default editor lines normalize each CRLF to LF.
    let recovered = EditorState::new_with_extensions(
        TextInput::Units(&raw),
        EditorSelection::single(0, 0),
        Extension::group([
            rust_language().utf16_extension(),
            INDENT_UNIT.of(IndentStyle::parse("\t").unwrap()),
        ]),
    )
    .unwrap();
    check_logical(&recovered, &row["logical"], "missing lifetime closer");
    let at = index(&row["logicalStrict"]["offset"]);
    let repair = ChangeSet::of(
        recovered.text().len(),
        [Change::new(
            at..at,
            recovered.to_text(&[u16::from(b'>')]).unwrap(),
        )],
    )
    .unwrap();
    let restored = recovered.update(&repair, None).unwrap().state;
    check_logical(&restored, &row["restored"], "inserted lifetime closer");
    check_logical(&recovered, &row["logical"], "retained missing closer");
    let result = EditorState::new_with_extensions(
        TextInput::Units(&raw),
        EditorSelection::single(0, 0),
        rust_language()
            .configure(Some(true), None)
            .utf16_extension(),
    );
    assert!(matches!(result,
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. }
        ))) if offset == index(&row["logicalStrict"]["offset"])
    ));
}
