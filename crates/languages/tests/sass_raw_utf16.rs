use std::num::NonZeroUsize;

use codemirror_languages::language::{
    lezer::{ParseError, SyntaxTree},
    sass::{
        SassDialect, SassTop, SassUnitViewport, SassUnitViewportError, parse_raw_utf16,
        parse_raw_utf16_ranges, sass_language,
    },
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{EditorSelection, EditorState, Text, TextInput},
};
use serde_json::{Value, json};

#[test]
fn both_dialects_match_pinned_raw_ranges_and_error_offsets() {
    let mut failures = Vec::new();
    for row in records().filter(|row| row["ranges"].is_null()) {
        let dialect = match row["dialect"].as_str().unwrap() {
            "scss" => SassDialect::Scss,
            "indented" => SassDialect::Indented,
            name => panic!("unknown Sass dialect: {name}"),
        };
        let top = top(&row);
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let parsed = parse_raw_utf16(dialect, top, &units, strict);
            if let Ok(tree) = &parsed {
                assert!(!tree.has_incremental_state());
                assert!(tree.configured_node_types().is_none());
                assert!(tree.highlight_context().is_none());
            }
            let raw = snapshot(parsed.as_ref().map_err(|err| *err));
            // Keep embedded CR and LF units as content. An owned job uses the
            // same actions, including synthetic indents in mixed-block recovery.
            let doc = Text::from_lines(&[&units]).unwrap();
            let language = sass_language(dialect).configure(Some(top), Some(strict));
            let state = EditorState::new_with_extensions(
                TextInput::Text(&doc),
                EditorSelection::single(0, 0),
                language.stock_viewport_extension_utf16(NonZeroUsize::MIN),
            );
            let label = row["name"].as_str().unwrap();
            let staged = match state {
                Ok(state) => match SassUnitViewport::default().ensure(&state, units.len(), 512) {
                    Ok((_, Some(syntax))) => {
                        assert!(syntax.complete());
                        snapshot(Ok(syntax.tree()))
                    }
                    Err(SassUnitViewportError::Parse(error)) => snapshot(Err(error)),
                    _ => panic!("no viewport result: {dialect:?}/{top:?}: {label} ({key})"),
                },
                Err(EditError::Configuration(ConfigurationError::StrictSyntax(error)))
                    if strict =>
                {
                    snapshot(Err(error))
                }
                Err(error) => {
                    panic!("viewport creation: {dialect:?}/{top:?}: {label} ({key}): {error:?}")
                }
            };
            for (mode, actual) in [("raw", raw), ("viewport", staged)] {
                if actual != row[key] {
                    failures.push(format!(
                        "{dialect:?}/{top:?}: {label} ({key}, {mode})\nwant: {}\n got: {actual}",
                        row[key]
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn indented_sass_recovers_across_range_seams() {
    for row in records().filter(|row| !row["ranges"].is_null()) {
        assert_eq!(row["dialect"], "indented");
        let top = top(&row);
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let ranges: Vec<_> = serde_json::from_value::<Vec<[usize; 2]>>(row["ranges"].clone())
            .unwrap()
            .into_iter()
            .map(|[from, to]| from..to)
            .collect();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let result =
                parse_raw_utf16_ranges(SassDialect::Indented, top, &units, &ranges, strict);
            let actual = snapshot(result.as_ref().map_err(|err| *err));
            assert_eq!(actual, row[key], "{top:?}: {} ({key})", row["name"]);
        }
    }
}

fn top(row: &Value) -> SassTop {
    match row["top"].as_str().unwrap() {
        "StyleSheet" => SassTop::Sheet,
        "Styles" => SassTop::Styles,
        name => panic!("unknown Sass top: {name}"),
    }
}

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/sass_raw_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn snapshot(parsed: Result<&SyntaxTree, ParseError>) -> Value {
    match parsed {
        Ok(tree) => {
            let mut pending = vec![(0, tree.root())];
            let mut nodes = Vec::new();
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
            json!({"nodes": nodes})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => json!({"native error": error.to_string()}),
    }
}
