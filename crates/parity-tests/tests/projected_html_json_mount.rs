//! Replay public configured HTML bases from the pinned Jinja, Liquid, and PHP bundles.

use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, Change, ChangeSet, ConfigurationError, EditError, EditorState, Extension, Precedence,
    Text, Transaction,
    autocomplete::brackets::close_brackets_enabled,
    language::{
        LanguageData,
        html::{HtmlBase, HtmlDocument, HtmlEmbeddedDocument, HtmlMountParser},
        javascript::JavascriptOptions,
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError},
    },
    language_data::{
        CloseBracketData, JsonLanguage, NativeLanguage, NativeSyntax, PhpBase, PhpSupportConfig,
        ScriptCompletionSource, attached_language_snapshot, jinja_with_html_base, json_language,
        liquid_with_html_base, php_configured,
    },
    lint::LintConfiguration,
};
use serde_json::{Value, json};

type Marker = NodeProp<&'static str>;

fn word_data(word: &'static str) -> LanguageData {
    LanguageData::default().with("wordChars", word)
}

fn support(host: &str, base: HtmlBase) -> Extension {
    match host {
        "jinja" => jinja_with_html_base(base),
        "liquid" => liquid_with_html_base(base),
        "php" => php_configured(PhpSupportConfig {
            plain: false,
            base: PhpBase::Html(base),
        }),
        _ => panic!("unexpected fixture host: {host}"),
    }
}

fn projection(syntax: &NativeSyntax) -> (&str, &HtmlDocument, Vec<Range<usize>>) {
    match syntax {
        NativeSyntax::Jinja(doc) => {
            let html = doc.html().unwrap();
            let document = html.document();
            (
                "jinja",
                document,
                html.source_ranges(0..document.text().len()).unwrap(),
            )
        }
        NativeSyntax::Liquid(doc) => {
            let html = doc.html().unwrap();
            let document = html.document();
            (
                "liquid",
                document,
                html.ranges().iter().map(|r| r.source.clone()).collect(),
            )
        }
        NativeSyntax::Php(doc) => {
            let html = doc.html().unwrap();
            let document = html.document();
            (
                "php",
                document,
                html.source_ranges(0..document.text().len()).unwrap(),
            )
        }
        _ => panic!("expected a projected HTML template host"),
    }
}

#[test]
fn ranged_json_trees_preserve_template_gaps() {
    for row in include_str!("fixtures/projected_html_json_ranges.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let host = row["host"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let strict = row["strict"].as_bool().unwrap();
        let language = json_language().configure(Some(strict), None);
        let base = HtmlBase::default().with_body(
            "script",
            |attrs| attrs.get("type") == Some(&"application/json"),
            HtmlMountParser::json(language.clone()),
        );
        let extension = support(host, base);
        let state = if let Some(edit) = row["edit"].as_array() {
            let previous = row["previous"].as_str().unwrap();
            let mut current = EditorState::with_extensions(previous, extension).unwrap();
            let retained = current.clone();
            let from = edit[0].as_u64().unwrap() as usize;
            let to = edit[1].as_u64().unwrap() as usize;
            let changes =
                ChangeSet::single(Change::new(from..to, edit[2].as_str().unwrap())).unwrap();
            current.update(Transaction::new(changes)).unwrap();
            assert_eq!(ranged_json_rows(&retained), row["retained"]);
            assert_eq!(current.text().as_str(), source);
            Ok(current)
        } else if row["stored"] == true {
            let text = Text::from_lines(&source.split('\n').collect::<Vec<_>>());
            EditorState::create_from_text(text, None, extension)
        } else {
            EditorState::with_extensions(source, extension).map_err(EditError::from)
        };
        if let Some(offset) = row["error"].as_u64() {
            assert!(
                matches!(state,
                    Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                        ParseError::UnexpectedToken { offset: actual, .. }
                    ))) if actual == offset as usize
                ),
                "{host}: {state:?}"
            );
            continue;
        }
        let state = state.unwrap();
        let snapshot = attached_language_snapshot(&state).unwrap();
        let (_, html, _) = projection(snapshot.syntax());
        let mount = &html.mounts()[0];
        assert_eq!(
            ranged_json_rows(&state),
            row["rows"],
            "{host}: {}",
            row["name"]
        );
        let doc = mount.json_document().unwrap();
        assert_eq!(doc.root().range().end, doc.text().len());
        assert!(doc.root().node_type().data_facet() == Some(language.data_facet()));
        let regions = language.find_regions(&state);
        assert!(regions.len() > 1);
        assert_eq!(
            regions
                .iter()
                .map(|part| &source[part.clone()])
                .collect::<String>(),
            doc.text().as_str()
        );
        let compact_at = |at: usize| {
            regions
                .iter()
                .map(|r| at.min(r.end).saturating_sub(r.start))
                .sum::<usize>()
        };
        let expected = row["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| {
                json!([
                    node[0],
                    node[1],
                    compact_at(node[2].as_u64().unwrap() as usize),
                    compact_at(node[3].as_u64().unwrap() as usize)
                ])
            })
            .collect::<Vec<_>>();
        let mut compact = Vec::new();
        let mut pending = vec![(0, doc.root())];
        while let Some((depth, node)) = pending.pop() {
            let range = node.range();
            compact.push(json!([depth, node.kind().name(), range.start, range.end]));
            pending.extend(node.children().rev().map(|child| (depth + 1, child)));
        }
        assert_eq!(compact, expected, "mount services use the ranged parse");
        if row["name"] == "gap crosses the recovery lookahead threshold" {
            // Compacting the input before parsing coalesces the two errors.
            let compact_only = language.parse(doc.text().as_str()).unwrap();
            let array = compact_only.root().children().next().unwrap();
            assert_eq!(array.children().filter(|node| node.is_error()).count(), 1);
            assert_eq!(compact.iter().filter(|node| node[1] == "⚠").count(), 2);
        }
    }
}

fn ranged_json_rows(state: &EditorState) -> Value {
    let snapshot = attached_language_snapshot(state).unwrap();
    let (_, html, _) = projection(snapshot.syntax());
    let (origin, tree) = html.mounts()[0].json_ranged_tree().unwrap();
    let mut nodes = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let span = node.range();
        nodes.push(json!([
            depth,
            node.name(),
            origin + span.start,
            origin + span.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

fn units(source: &str, at: usize) -> usize {
    assert!(!(source[..at].ends_with('\r') && source[at..].starts_with('\n')));
    source[..at].replace("\r\n", "\n").encode_utf16().count()
}

fn wire(source: &str, range: &Range<usize>) -> [usize; 4] {
    [
        units(source, range.start),
        units(source, range.end),
        range.start,
        range.end,
    ]
}

fn clip(range: &Range<usize>, segments: &[Range<usize>]) -> Vec<Range<usize>> {
    segments
        .iter()
        .filter_map(|segment| {
            let from = segment.start.max(range.start);
            let to = segment.end.min(range.end);
            (from < to || (range.is_empty() && from == to)).then_some(from..to)
        })
        .collect()
}

fn ranges(row: &Value, field: &str, source: &str) -> Vec<Range<usize>> {
    serde_json::from_value::<Vec<[usize; 4]>>(row[field].clone())
        .unwrap()
        .into_iter()
        .map(|r| {
            let range = r[2]..r[3];
            assert_eq!(wire(source, &range), r);
            range
        })
        .collect()
}

fn compare(state: &EditorState, row: &Value, configured: &JsonLanguage, marker: &Marker) {
    let source = row["source"].as_str().unwrap();
    let context = format!("{} {}", row["host"], row["step"]);
    assert_eq!(state.text().as_str(), source, "{context}");
    let snapshot = attached_language_snapshot(state).unwrap();
    let (host, html, segments) = projection(snapshot.syntax());
    assert_eq!(row["language"], host, "{context}");
    assert_eq!(
        json!(segments.iter().map(|r| wire(source, r)).collect::<Vec<_>>()),
        row["overlay"],
        "{context}"
    );
    assert_eq!(JsonLanguage::active_name(state), None);
    assert!(!LintConfiguration::get(state).has_sources());
    assert!(!close_brackets_enabled(state).unwrap());

    let expected_envelopes = ranges(row, "json", source);
    let expected_json: Vec<_> = expected_envelopes
        .iter()
        .flat_map(|r| clip(r, &segments))
        .collect();
    for lang in [json_language(), configured] {
        assert_eq!(
            lang.find_pinned_regions(state),
            expected_envelopes,
            "{context}: enclosing JSON regions"
        );
        assert_eq!(
            lang.find_regions(state),
            expected_json,
            "{context}: JSON regions"
        );
    }
    let expected_mounts = row["mounts"].as_array().unwrap();
    assert_eq!(html.mounts().len(), expected_mounts.len(), "{context}");
    let mut js_regions = Vec::new();
    for (mount, expected) in html.mounts().iter().zip(expected_mounts) {
        let coords: [usize; 4] = serde_json::from_value(expected[0].clone()).unwrap();
        let envelope = coords[2]..coords[3];
        assert_eq!(wire(source, &envelope), coords);
        let pieces = clip(&envelope, &segments);
        let mut base = 0;
        let mut actual = Vec::new();
        for segment in &segments {
            let compact = base..base + segment.len();
            for part in clip(&mount.range(), std::slice::from_ref(&compact)) {
                actual.push(segment.start + part.start - base..segment.start + part.end - base);
            }
            if mount.range().is_empty() && !actual.is_empty() {
                break;
            }
            base = compact.end;
        }
        assert_eq!(actual, pieces, "{context}: child source pieces");
        let text: String = actual.iter().map(|r| &source[r.clone()]).collect();
        let is_json = if let Some(doc) = mount.json_document() {
            let root = doc.root();
            assert_eq!(
                json!(root.node_type().prop(marker)),
                expected[2],
                "{context}"
            );
            assert_eq!(root.kind().name(), expected[1]);
            assert_eq!(doc.text().as_str(), text);
            true
        } else {
            let HtmlEmbeddedDocument::Javascript(js) = mount.document() else {
                panic!("{context}: expected a stock JSON MIME script");
            };
            assert_eq!(js.root().kind().name(), "SingleExpression");
            assert_eq!(js.root().kind().name(), expected[1]);
            assert_eq!(js.text().as_str(), text);
            js_regions.push(envelope);
            false
        };
        let language = if is_json {
            NativeLanguage::Json
        } else {
            NativeLanguage::Javascript(JavascriptOptions::default())
        };
        if !mount.range().is_empty() {
            assert_eq!(
                snapshot.language_at(pieces[0].start, Assoc::After),
                Some(language),
                "{context}"
            );
        }
    }
    assert_eq!(js_regions, ranges(row, "js", source));

    for probe in row["probes"].as_array().unwrap() {
        let at = probe[1].as_u64().unwrap() as usize;
        assert_eq!(units(source, at) as u64, probe[0]);
        for (i, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
            let active = configured.is_active_at(state, at, side);
            assert_eq!(json_language().is_active_at(state, at, side), active);
            let actual = json!([
                active,
                state.language_data_at::<&str>("wordChars", at, side),
                state
                    .language_data_at::<CloseBracketData>("closeBrackets", at, side)
                    .into_iter()
                    .map(|data| data.brackets)
                    .collect::<Vec<_>>(),
                state
                    .language_data_at::<fn(&str) -> bool>("indentOnInput", at, side)
                    .into_iter()
                    .map(|rule| [" }", " ]"].map(rule))
                    .collect::<Vec<_>>(),
                state
                    .language_data_at::<ScriptCompletionSource>("autocomplete", at, side)
                    .len(),
            ]);
            let expected = &probe[i + 2];
            assert_eq!(actual, *expected, "{context} at byte {at}, {side:?}");
            let alternate = expected[1] == json!(["alternate-entry", "alternate-base"]);
            let defaults = snapshot.data_at(at, side);
            assert_eq!(
                defaults
                    .iter()
                    .any(|row| row.get::<&str>("wordChars") == Some(&"alternate-base")),
                alternate,
                "{context} at byte {at}, {side:?}: snapshot alternate facet"
            );
            if active {
                assert_eq!(defaults.len(), 1);
                assert!(defaults[0].get::<&str>("wordChars").is_none());
                assert_eq!(
                    defaults[0]
                        .get::<CloseBracketData>("closeBrackets")
                        .unwrap()
                        .brackets,
                    Some(&["[", "{", "\""][..]),
                    "{context} at byte {at}, {side:?}: snapshot JSON facet"
                );
            }
        }
    }
    for (at, _) in source.match_indices(['😀', '\r']) {
        // There is no matching editor position inside a scalar or inside CRLF.
        for side in [Assoc::Before, Assoc::After] {
            let invalid = at + 1;
            assert!(!configured.is_active_at(state, invalid, side), "{context}");
            if expected_json.iter().any(|range| range.contains(&invalid)) {
                assert!(snapshot.data_at(invalid, side).is_empty(), "{context}");
            }
            assert!(
                state
                    .language_data_at::<&str>("wordChars", invalid, side)
                    .is_empty()
            );
        }
    }
}

fn edit(row: &Value, source: &str) -> ChangeSet {
    let (from, to, start, end, insert): (usize, usize, usize, usize, String) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    assert_eq!(wire(source, &(start..end)), [from, to, start, end]);
    ChangeSet::single(Change::new(start..end, insert)).unwrap()
}

#[test]
fn replay_projected_json_mounts() {
    let rows: Vec<Value> = include_str!("fixtures/projected_html_json_mount.jsonl")
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let marker = NodeProp::new();
    let json = json_language();
    let configured = json
        .configure(Some(true), Some("embedded-json"))
        .with_node_props(&[marker.add(|row| row.is_top().then_some("typed"))]);
    let alternate = LanguageFacet::new(Some(word_data("alternate-base")));
    let alternate_root = configured.with_node_props(&[
        marker.add(|row| row.is_top().then_some("attribute")),
        LANGUAGE_DATA.add({
            let alternate = alternate.clone();
            move |row| row.is_top().then(|| Some(alternate.clone()))
        }),
    ]);
    let base_for = |child| {
        HtmlBase::default()
            .with_body(
                "script",
                |attrs| {
                    attrs.get("type") == Some(&"application/json")
                        && attrs.get("mode") == Some(&"typed")
                },
                HtmlMountParser::json(child),
            )
            .with_attribute(
                "data-json",
                None,
                HtmlMountParser::json(alternate_root.clone()),
            )
    };

    for host in ["jinja", "liquid", "php"] {
        let with_base = |base| {
            Extension::group([
                support(host, base),
                json.data(word_data("ordinary")),
                configured
                    .data(word_data("high"))
                    .with_precedence(Precedence::High),
                alternate.of(word_data("alternate-entry")),
            ])
        };
        let extension = with_base(base_for(configured.clone()));
        let open = |row: &Value, extension: &Extension| {
            EditorState::with_extensions(row["source"].as_str().unwrap(), extension.clone())
                .unwrap()
        };
        let mut steps = rows.iter().filter(|row| row["host"] == host);
        let first = steps.next().unwrap();
        assert_eq!(first["step"], "initial");
        let retained = open(first, &extension);
        let saved = attached_language_snapshot(&retained).unwrap();
        compare(&retained, first, &configured, &marker);
        let mut state = retained.clone();
        for row in &mut steps {
            match row["step"].as_str().unwrap() {
                "strict" => {
                    check_strict(row, &extension);
                }
                "body touches gaps" => compare(&open(row, &extension), row, &configured, &marker),
                "empty raw body" => {
                    let recovery = configured.configure(Some(false), None);
                    let extension = with_base(base_for(recovery.clone()));
                    compare(&open(row, &extension), row, &recovery, &marker);
                }
                "enter route" | "leave route" => {
                    state
                        .update(Transaction::new(edit(row, state.text().as_str())))
                        .unwrap();
                    compare(&state, row, &configured, &marker);
                    compare(&open(row, &extension), row, &configured, &marker);
                }
                step => panic!("unexpected fixture step: {step}"),
            }
        }
        assert!(Arc::ptr_eq(
            &saved,
            &attached_language_snapshot(&retained).unwrap()
        ));
        compare(&retained, first, &configured, &marker);
    }
}

fn check_strict(row: &Value, extension: &Extension) {
    let source = row["source"].as_str().unwrap();
    let invalid = row["invalid"].as_str().unwrap();
    let mut state = EditorState::with_extensions(source, extension.clone()).unwrap();
    let snapshot = attached_language_snapshot(&state).unwrap();
    let Err(ConfigurationError::StrictSyntax(error)) =
        EditorState::with_extensions(invalid, extension.clone())
    else {
        panic!("{}: expected initial strict syntax error", row["host"]);
    };
    let ParseError::UnexpectedToken { offset, .. } = error else {
        panic!(
            "{}: expected an unexpected token error, got {error}",
            row["host"]
        );
    };
    let reported = json!([
        "SyntaxError",
        format!("No parse at {}", units(invalid, offset))
    ]);
    assert_eq!(
        reported, row["openError"],
        "{}: cold parse at byte {offset}",
        row["host"]
    );
    assert_eq!(reported, row["updateError"]);
    assert_eq!(
        state.update(Transaction::new(edit(row, source))),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            error
        ))),
        "{}: edit",
        row["host"]
    );
    assert_eq!(state.text().as_str(), source);
    assert!(Arc::ptr_eq(
        &snapshot,
        &attached_language_snapshot(&state).unwrap()
    ));
}
