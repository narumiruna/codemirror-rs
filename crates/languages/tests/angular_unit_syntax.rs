use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::brackets::utf16::CloseBracketData;
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        angular::{AngularRegionKind, angular_syntax_utf16, angular_utf16_extension},
        css::css_language,
        html::{HtmlUnitSyntax, html_language, html_syntax_utf16},
        javascript::{JavascriptOptions, javascript_language},
        lezer::{
            CLOSED_BY, ISOLATE, Isolation, SyntaxTree, cursor_lr_syntax_utf16,
            select_lr_parent_syntax_utf16, unit_highlight_snapshot,
        },
        utf16::{BracketConfig, IndentContext, foldable, get_indentation, match_brackets},
    },
    language_data::NativeLanguage,
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

const CAPTURE: &str = include_str!("fixtures/angular_unit_syntax.jsonl");

fn create(row: &Value, extension: Extension) -> EditorState {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            extension,
            StateConfig::default()
                .with_line_separator(&[b'|' as u16])
                .into(),
            html_language().utf16_data(LanguageData::default().with("probe", 'H')),
            css_language().utf16_data(LanguageData::default().with("probe", 'C')),
            javascript_language(Default::default())
                .utf16_data(LanguageData::default().with("probe", 'J')),
        ]),
    )
    .unwrap()
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn check_nodes(tree: &SyntaxTree, len: usize, expected: &Value, label: &str) {
    let root = tree.root();
    assert_eq!(root.range(), 0..len, "{label}: {}", root.name());
    assert!(root.node_type().unwrap().is_top());
    let mut pending = vec![(0, root)];
    let mut expected = expected.as_array().unwrap().iter();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        assert!(range.start <= range.end && range.end <= len);
        assert_eq!(
            Some(&json!([
                depth,
                node.term(),
                node.name(),
                range.start,
                range.end
            ])),
            expected.next(),
            "{label}: {} at {range:?}",
            root.name(),
        );
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    assert!(
        expected.next().is_none(),
        "{label}: missing {} nodes",
        root.name()
    );
}

fn check_mount(
    doc: &Text,
    range: Range<usize>,
    tree: &SyntaxTree,
    want: &Value,
    kind: NativeLanguage,
    label: &str,
) {
    assert_eq!(
        json!([range.start, range.end]),
        want["range"],
        "{label}: {}",
        tree.root().name()
    );
    assert_eq!(
        json!(doc.slice(range.clone()).unwrap().to_lines()),
        want["lines"],
        "{label}: {range:?}"
    );
    assert_eq!(
        tree.root().language_id(),
        Some(kind.highlight_id()),
        "{label}: {range:?}"
    );
    check_nodes(tree, range.len(), &want["nodes"], label);
}

fn check_host(host: &HtmlUnitSyntax, state: &EditorState, row: &Value, label: &str) {
    let doc = state.text();
    assert_eq!(host.text(), doc);
    assert_eq!(
        host.tree().root().language_id(),
        Some(NativeLanguage::Html.highlight_id())
    );
    check_nodes(host.tree(), doc.len(), &row["host"], label);
    let mounts = row["htmlMounts"].as_array().unwrap();
    assert_eq!(host.mounts().len(), mounts.len(), "{label}: HTML mounts");
    for (mount, want) in host.mounts().iter().zip(mounts) {
        let kind = match want["dialect"].as_str() {
            Some(dialect) => NativeLanguage::Javascript(JavascriptOptions {
                typescript: dialect == "ts",
                jsx: dialect == "jsx",
            }),
            None => NativeLanguage::Css,
        };
        check_mount(doc, mount.range(), mount.tree(), want, kind, label);
        assert_eq!(*mount.text(), doc.slice(mount.range()).unwrap());
        assert!(mount.data_facet().is_some());
    }
}

fn check(state: &EditorState, row: &Value) {
    let label = row["label"].as_str().unwrap();
    let doc = state.text();
    assert_eq!(json!(doc.to_lines()), row["lines"], "{label}");
    let angular = angular_syntax_utf16(state).unwrap();
    assert_eq!(
        angular.is_some(),
        row["active"].as_bool().unwrap(),
        "{label}"
    );
    let html = html_syntax_utf16(state).unwrap();
    let Some(syntax) = angular else {
        check_host(&html.unwrap(), state, row, label);
        return;
    };
    assert!(html.is_none());
    check_host(syntax.host(), state, row, label);
    check_data(state, row, label);
    check_services(state, &row["services"], label);
    let regions = row["templates"].as_array().unwrap();
    assert_eq!(
        syntax.regions().len(),
        regions.len(),
        "{label}: Angular regions"
    );
    for (region, want) in syntax.regions().iter().zip(regions) {
        let top = match region.kind() {
            AngularRegionKind::Content => "Content",
            AngularRegionKind::Attribute => "Attribute",
        };
        assert_eq!(region.tree().root().name(), top);
        check_mount(
            doc,
            region.range(),
            region.tree(),
            want,
            NativeLanguage::Angular,
            label,
        );
        let scripts = want["scripts"].as_array().unwrap();
        assert_eq!(
            region.scripts().len(),
            scripts.len(),
            "{label}: scripts at {:?}",
            region.range()
        );
        for (script, want) in region.scripts().iter().zip(scripts) {
            assert_eq!(want["dialect"], "js");
            assert!(
                script.tree().root().node_type().unwrap().data_facet()
                    == Some(javascript_language(Default::default()).data_facet())
            );
            check_mount(
                doc,
                script.range(),
                script.tree(),
                want,
                NativeLanguage::Javascript(Default::default()),
                label,
            );
        }
    }
}

fn check_data(state: &EditorState, row: &Value, label: &str) {
    let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    let comment = |line: Option<&str>, open, close| CommentTokens {
        line: line.map(units),
        block: Some((units(open), units(close))),
    };
    let providers = at(&row["dataProviders"]);
    let mut directed = row["data"].as_str().unwrap().chars();
    let mut neutral = row["neutral"].as_str().unwrap().chars();
    for pos in 0..=state.text().len() {
        for (side, code) in [
            (-1.0, directed.next().unwrap()),
            (0.0, neutral.next().unwrap()),
            (1.0, directed.next().unwrap()),
        ] {
            let point = format!("{label}: data at {pos} side {side}");
            let probe = if code == 'X' { 'J' } else { code };
            assert_eq!(
                state
                    .language_data_at_with_side::<char>("probe", pos, side)
                    .unwrap(),
                vec![probe; if probe == '-' { 0 } else { providers }],
                "{point}"
            );
            let expected = match code {
                'H' => vec![comment(None, "<!--", "-->")],
                'C' => vec![comment(None, "/*", "*/")],
                'J' => vec![comment(Some("//"), "/*", "*/")],
                'X' => vec![comment(None, "{/*", "*/}"), comment(Some("//"), "/*", "*/")],
                '-' => Vec::new(),
                _ => panic!("unknown data code {code}"),
            };
            assert_eq!(
                state
                    .language_data_at_with_side::<CommentTokens>("commentTokens", pos, side)
                    .unwrap(),
                (0..providers)
                    .flat_map(|_| expected.iter().cloned())
                    .collect::<Vec<_>>(),
                "{point}: comments"
            );
            let brackets: Option<&[&str]> = match probe {
                'H' => Some(&["[", "{", "\""]),
                'J' => Some(&["(", "[", "{", "'", "\"", "`"]),
                _ => None,
            };
            let expected =
                brackets.map(|parts| Some(parts.iter().map(|part| units(part)).collect()));
            assert_eq!(
                state
                    .language_data_at_with_side::<CloseBracketData>("closeBrackets", pos, side)
                    .unwrap()
                    .into_iter()
                    .map(|data| data.brackets)
                    .collect::<Vec<_>>(),
                (0..providers)
                    .filter_map(|_| expected.clone())
                    .collect::<Vec<_>>(),
                "{point}: brackets"
            );
        }
    }
    assert!(
        directed.next().is_none() && neutral.next().is_none(),
        "{label}"
    );
}

fn check_services(state: &EditorState, services: &Value, label: &str) {
    let doc = state.text();
    let range = |range: Range<usize>| [range.start, range.end];
    let context = IndentContext::new(state, Default::default()).unwrap();
    let lines = || (1..=doc.line_count()).map(|n| doc.line(n).unwrap().range);
    let folds: Vec<_> = lines()
        .map(|line| foldable(state, line).map(range))
        .collect();
    let indentation: Vec<_> = lines()
        .map(|line| get_indentation(&context, line.start).unwrap())
        .collect();
    assert_eq!(json!(folds), services["folds"], "{label} folds");
    assert_eq!(
        json!(indentation),
        services["indents"],
        "{label} indentation"
    );
    for probe in services["parents"].as_array().unwrap() {
        let at = at(&probe[0]);
        let selected = state
            .update(
                &ChangeSet::of(doc.len(), []).unwrap(),
                Some(EditorSelection::single(at, at)),
            )
            .unwrap()
            .state;
        let parent = select_lr_parent_syntax_utf16(&selected)
            .unwrap()
            .map(|plan| {
                let main = plan.selection.unwrap().main();
                [main.from(), main.to()]
            });
        assert_eq!(json!(parent), probe[1], "{label} parent at {at}");
    }
    for probe in services["motions"].as_array().unwrap() {
        let at = at(&probe[0]);
        let selected = state
            .update(
                &ChangeSet::of(doc.len(), []).unwrap(),
                Some(EditorSelection::single(at, at)),
            )
            .unwrap()
            .state;
        let motions = [Assoc::Before, Assoc::After].map(|side| {
            cursor_lr_syntax_utf16(&selected, side)
                .unwrap()
                .map(|plan| plan.selection.unwrap().main().head())
        });
        assert_eq!(json!(motions), probe[1], "{label} motion at {at}");
    }
    for probe in services["brackets"].as_array().unwrap() {
        let at = at(&probe[0]);
        let side = if probe[1] == -1 {
            Assoc::Before
        } else {
            Assoc::After
        };
        let hit = match_brackets(state, at, side, BracketConfig::default())
            .unwrap()
            .map(|hit| json!([range(hit.start), hit.end.map(range), hit.matched]));
        assert_eq!(json!(hit), probe[2], "{label} brackets at {at} {side:?}");
    }
}

#[test]
fn angular_unit_snapshots_match_the_pinned_wrapper() {
    let slot = Compartment::new();
    let mut rows = CAPTURE
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .peekable();
    let pins = rows.next().unwrap();
    assert!(pins["pins"].as_array().unwrap().contains(&json!([
        "@codemirror/lang-angular", "0.1.4",
        "sha512-oap+gsltb/fzdlTQWD6BFF4bSLKcDnlxDsLdePiJpCVNKWXSTAbiiQeYI3UmES+BLAdkmIC1WjyztC1pi/bX4g=="
    ])));
    while rows.peek().unwrap()["label"] != "initial winner" {
        let row = rows.next().unwrap();
        check(&create(&row, angular_utf16_extension()), &row);
    }
    let initial = rows.next().unwrap();
    let first = create(
        &initial,
        Extension::group([
            slot.of(angular_utf16_extension()),
            html_language().with_stock_mounts().utf16_extension(),
        ]),
    );
    check(&first, &initial);
    let mut state = first.clone();
    for row in rows {
        let transition = &row["transition"];
        if transition["retain"] == true {
            check(&first, &row);
            continue;
        }
        let change = if let Some(edit) = transition["edit"].as_array() {
            Some(Change::new(at(&edit[0])..at(&edit[1]), Text::default()))
        } else if let Some(insert) = transition["insert"].as_array() {
            let units = insert
                .iter()
                .map(|unit| u16::try_from(at(unit)).unwrap())
                .collect::<Vec<_>>();
            let lines = units
                .split(|&unit| unit == u16::from(b'|'))
                .collect::<Vec<_>>();
            Some(Change::new(0..0, Text::from_lines(&lines).unwrap()))
        } else {
            None
        };
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), change).unwrap());
        if let Some(active) = transition["angular"].as_bool() {
            plan.effects.push(slot.reconfigure(if active {
                angular_utf16_extension()
            } else {
                Extension::default()
            }));
        }
        if !transition["selection"].is_null() {
            let anchor = at(&transition["selection"]);
            plan.selection = Some(EditorSelection::single(anchor, anchor));
        }
        let next = plan.apply(&state).unwrap().state;
        if let (Some(before), Some(after)) = (
            angular_syntax_utf16(&state).unwrap(),
            angular_syntax_utf16(&next).unwrap(),
        ) {
            assert_eq!(
                Arc::ptr_eq(&before, &after),
                !transition["selection"].is_null()
            );
        }
        check(&next, &row);
        state = next;
    }
}

#[test]
fn typed_angular_rows_keep_pinned_braces_and_isolation() {
    let row = json!({"lines": ["{{user}}".encode_utf16().collect::<Vec<_>>()]});
    let state = create(&row, angular_utf16_extension());
    let syntax = angular_syntax_utf16(&state).unwrap().unwrap();
    let interpolation = syntax.regions()[0].tree().root().children().next().unwrap();
    assert_eq!(interpolation.name(), "Interpolation");
    assert_eq!(interpolation.prop(&ISOLATE), Some(&Some(Isolation::Auto)));
    let open = interpolation.children().next().unwrap();
    assert_eq!(open.name(), "{{");
    assert_eq!(open.prop(&CLOSED_BY).unwrap(), &["}}"]);
    let style = open.style_tags(&["Content", "Interpolation"]).unwrap();
    assert_eq!(style.tags[0].name(), "brace");
}

#[test]
fn angular_services_use_exact_units_and_retained_state() {
    // The capture has a surrogate pair, lone surrogates, a literal CRLF, and
    // two stored breaks; only the stored breaks count as editor lines.
    let row = CAPTURE
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["label"] == "literal units in mounted script")
        .unwrap();
    let slot = Compartment::new();
    let html = html_language();
    let js = javascript_language(Default::default());
    let state = create(&row, slot.of(angular_utf16_extension()));
    assert_eq!(json!(state.text().to_lines()), row["lines"]);
    let probe = |state: &EditorState, pos, side| {
        state.language_data_at::<char>("probe", pos, side).unwrap()
    };
    for (at, before, after) in [
        (0, "H", "H"),
        (3, "H", ""),
        (12, "", "J"),
        (14, "J", "J"),
        (17, "J", "J"),
        (18, "J", "J"),
        (21, "J", ""),
        (22, "", "H"),
        (23, "H", ""),
        (25, "", "J"),
        (31, "J", "J"),
        (37, "J", ""),
        (39, "", "H"),
    ] {
        for (side, expected) in [(Assoc::Before, before), (Assoc::After, after)] {
            assert_eq!(
                probe(&state, at, side),
                expected.chars().collect::<Vec<_>>(),
                "{at} {side:?}"
            );
            assert_eq!(
                js.is_active_at_utf16(&state, at, side).unwrap(),
                expected == "J"
            );
        }
    }
    let snapshot = unit_highlight_snapshot(&state).unwrap().unwrap();
    let syntax = angular_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(
        snapshot.highlight_context(12..21),
        syntax.regions()[0].scripts()[0].tree().highlight_context()
    );
    assert_eq!(
        snapshot.highlight_context(11..12),
        syntax.regions()[0].tree().highlight_context()
    );
    assert_eq!(snapshot.highlight_context(11..13), None);
    assert_eq!(snapshot.highlight_context(24..26), None);
    assert!(snapshot.highlights(0..state.text().len() + 1).is_none());
    for range in [14..15, 15..16, 16..18, 18..19, 19..20] {
        let hit = snapshot.highlights(range.clone()).unwrap().next().unwrap();
        assert_eq!(hit.range, range);
        assert_eq!(hit.tags[0].name(), "string");
    }
    assert!(js.find_regions_utf16(&state).unwrap().is_empty());
    let deletion = Change::new(14..15, Text::default());
    let edited = state
        .update(
            &ChangeSet::of(state.text().len(), [deletion]).unwrap(),
            None,
        )
        .unwrap()
        .state;
    assert_eq!(probe(&edited, 20, Assoc::Before), vec!['J']);
    assert!(probe(&edited, 20, Assoc::After).is_empty());
    let mut plan = TransactionPlan::new(ChangeSet::of(edited.text().len(), []).unwrap());
    plan.effects
        .push(slot.reconfigure(html.with_stock_mounts().utf16_extension()));
    let switched = plan.apply(&edited).unwrap().state;
    assert!(angular_syntax_utf16(&switched).unwrap().is_none());
    assert_eq!(probe(&switched, 12, Assoc::After), vec!['H']);
    assert!(
        switched
            .language_data_at::<CloseBracketData>("closeBrackets", 0, Assoc::After)
            .unwrap()
            .is_empty()
    );
    assert_eq!(probe(&state, 20, Assoc::After), vec!['J']);
    assert_eq!(
        snapshot.highlights(20..21).unwrap().next().unwrap().range,
        20..21
    );
}

#[test]
fn angular_replacement_in_opener_blocks_left_metadata_entry_to_stock_body() {
    let source = "<script [x]='y'>f()</script><style style='{{x}}'>p{}</style><script></script>";
    let row = json!({"lines": [source.encode_utf16().collect::<Vec<_>>()]});
    let state = create(&row, angular_utf16_extension());
    let (html, css, js) = (
        html_language(),
        css_language(),
        javascript_language(Default::default()),
    );
    let script = source.find("f()").unwrap();
    let style = source.find("p{}").unwrap();
    let empty = source.rfind("</script>").unwrap();
    assert!(
        html.is_active_at_utf16(&state, script, Assoc::Before)
            .unwrap()
    );
    assert!(js.is_active_at_utf16(&state, script, Assoc::After).unwrap());
    assert!(
        html.is_active_at_utf16(&state, style, Assoc::Before)
            .unwrap()
    );
    assert!(css.is_active_at_utf16(&state, style, Assoc::After).unwrap());
    for side in [Assoc::Before, Assoc::After] {
        assert!(js.is_active_at_utf16(&state, empty, side).unwrap());
    }
    assert_eq!(
        js.find_regions_utf16(&state).unwrap(),
        [script..script + 3, empty..empty]
    );
    assert_eq!(
        css.find_regions_utf16(&state).unwrap().as_slice(),
        std::slice::from_ref(&(style..style + 3))
    );
    assert_eq!(
        html.find_regions_utf16(&state).unwrap().as_slice(),
        std::slice::from_ref(&(0..source.len()))
    );
}
