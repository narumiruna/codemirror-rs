use std::{collections::HashMap, ops::Range, ptr, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::{CompletionSource, completion_sources_at};
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        HighlightContext, HighlightTag, TagModifier,
        css::{
            CssLanguage, CssTop, css_language, css_syntax_utf16,
            utf16::{CssPropertySnapshot, css_completion_source, css_completion_support},
        },
        lezer::{
            LANGUAGE_DATA, LanguageFacet, LrUnitFold, LrUnitIndent, UNIT_FOLD, UNIT_INDENT,
            style_tags, unit_highlight_snapshot,
        },
        utf16::{IndentContext, IndentOptions, foldable, get_indentation},
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatter, YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::{NativeLanguage, yaml_language},
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

const SIDES: [Assoc; 2] = [Assoc::Before, Assoc::After];

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/css_frontmatter_utf16.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn lines(row: &Value) -> Vec<Vec<u16>> {
    serde_json::from_value(row["lines"].clone()).unwrap()
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn wrapper(css: CssLanguage) -> Extension {
    YamlUnitFrontmatterLanguage::new(move |input| css.parse_utf16(input)).extension()
}

fn state(doc: &Text, parser: Extension, support: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&units("|\r\n|"))
                .into(),
            parser,
            support,
        ]),
    )
    .unwrap()
}

fn check_query(
    state: &EditorState,
    name: &str,
    row: &Value,
    samples: &[Vec<u16>],
    fixed: &HashMap<String, Value>,
) {
    let pos = serde_json::from_value(row["pos"].clone()).unwrap();
    let before = completion_sources_at(state, pos).unwrap();
    let after = state
        .language_data_at::<CompletionSource>("autocomplete", pos, Assoc::After)
        .unwrap();
    assert_eq!(json!(before.len()), row["before"], "{name}: left side");
    assert_eq!(json!(after.len()), row["after"], "{name}: right side");
    assert!(
        before
            .iter()
            .chain(&after)
            .all(|active| Arc::ptr_eq(active, css_completion_source()))
    );
    let source = if row["direct"] == true {
        Some(css_completion_source())
    } else {
        before.first()
    };
    for (index, explicit) in [false, true].into_iter().enumerate() {
        let expected = &row["results"][index];
        let actual = source.and_then(|source| source(state, pos, explicit).unwrap());
        if expected.is_null() {
            assert!(
                actual.is_none(),
                "{name}: unexpected result (explicit={explicit})"
            );
            continue;
        }
        let info = format!("{name} (explicit={explicit})");
        let actual = actual.unwrap_or_else(|| panic!("{info}: missing CSS result at {pos}"));
        assert_eq!(json!(actual.from), expected["from"], "{info}");
        assert_eq!(actual.to, None, "{info}");
        assert_eq!(actual.ready(pos).range, actual.from..pos, "{info}");
        assert!(actual.filter, "{info}");
        let again = source.unwrap()(state, pos, explicit).unwrap().unwrap();
        let shared = expected["shared"].as_bool().unwrap();
        assert_eq!(
            Arc::ptr_eq(&actual.options, &again.options),
            shared,
            "{info}"
        );
        for (a, b) in actual.options.iter().zip(again.options.iter()) {
            assert_eq!(Arc::ptr_eq(a, b), shared, "{info}");
        }
        let options = actual
            .options
            .iter()
            .map(|option| {
                json!([
                    option.label,
                    String::from_utf16(option.kind.as_ref().unwrap()).unwrap(),
                    option.insert,
                ])
            })
            .collect::<Vec<_>>();
        let expected_options = expected["fixed"]
            .as_str()
            .map_or(&expected["options"], |key| &fixed[key]);
        assert_eq!(&json!(options), expected_options, "{info}: options");
        let valid = actual.valid_for.unwrap();
        assert_eq!(
            json!(
                samples
                    .iter()
                    .map(|s| valid(s, 0..s.len(), state))
                    .collect::<Vec<_>>()
            ),
            expected["valid"],
            "{info}: validity"
        );
    }
}

fn check_services(state: &EditorState, css: &CssLanguage, row: &Value) -> Arc<YamlUnitFrontmatter> {
    assert!(css_syntax_utf16(state).unwrap().is_none());
    let syntax = yaml_frontmatter_syntax_utf16(state).unwrap().unwrap();
    let body = syntax.body.as_ref().unwrap();
    assert_eq!(
        json!(syntax.header.as_ref().map(|m| span(m.range.clone()))),
        row["mounts"]["FrontmatterContent"],
        "header mount"
    );
    assert_eq!(
        json!(span(body.range.clone())),
        row["mounts"]["Body"],
        "body mount"
    );
    assert_eq!(body.tree.root().range(), 0..body.range.len());
    let root = css
        .node_types()
        .find(|ty| ty.term() == CssTop::Sheet.term())
        .unwrap();
    assert!(ptr::eq(body.tree.root().node_type().unwrap(), root));
    let context = HighlightContext::new(NativeLanguage::Css.into())
        .with_root(root.id(), root.data_facet().map(LanguageFacet::id));
    let highlights = unit_highlight_snapshot(state).unwrap().unwrap();
    assert_eq!(
        highlights.highlight_context(body.range.clone()),
        (!body.range.is_empty()).then_some(context)
    );
    if body.range.start > 0 && !body.range.is_empty() {
        assert!(
            highlights
                .highlight_context(body.range.start - 1..body.range.end)
                .is_none()
        );
    }
    for (range, expected) in [
        (0..state.text().len(), &row["highlights"]),
        (body.range.clone(), &row["scoped"]),
    ] {
        let mut runs: Vec<(usize, usize, String)> = Vec::new();
        for s in highlights.highlights(range).unwrap() {
            let style = s
                .tags
                .iter()
                .map(|tag| match tag.modifiers() {
                    [] => tag.name(),
                    [TagModifier::Constant] if tag.name() == "className" => "className.constant",
                    _ => panic!("unexpected tag {tag:?}"),
                })
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(last) = runs.last_mut()
                && last.1 == s.range.start
                && last.2 == style
            {
                last.1 = s.range.end;
            } else {
                runs.push((s.range.start, s.range.end, style));
            }
        }
        assert_eq!(&json!(runs), expected, "highlights");
    }
    let indent = IndentContext::new(state, IndentOptions::default()).unwrap();
    let (folds, indents): (Vec<_>, Vec<_>) = (1..=state.text().line_count())
        .map(|n| {
            let range = state.text().line(n).unwrap().range;
            (
                foldable(state, range.clone()).map(span),
                get_indentation(&indent, range.start).unwrap(),
            )
        })
        .unzip();
    assert_eq!(json!(folds), row["folds"]);
    assert_eq!(json!(indents), row["indents"]);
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
    for query in row["data"].as_array().unwrap() {
        let pos = serde_json::from_value(query[0].clone()).unwrap();
        let data = SIDES.map(|side| {
            let comments = state
                .language_data_at::<CommentTokens>("commentTokens", pos, side)
                .unwrap()
                .into_iter()
                .map(|value| {
                    let string = |units| String::from_utf16(units).unwrap();
                    if let Some(line) = &value.line {
                        json!(string(line))
                    } else {
                        let (open, close) = value.block.as_ref().unwrap();
                        json!([string(open), string(close)])
                    }
                })
                .collect::<Vec<_>>();
            json!([
                css.is_active_at_utf16(state, pos, side).unwrap(),
                yaml_language()
                    .is_active_at_utf16(state, pos, side)
                    .unwrap(),
                comments,
                state
                    .language_data_at::<Vec<u16>>("wordChars", pos, side)
                    .unwrap()
                    .iter()
                    .map(|u| String::from_utf16(u).unwrap())
                    .collect::<Vec<_>>(),
                state.language_data_at::<&str>("probe", pos, side).unwrap(),
                state
                    .language_data_at::<CompletionSource>("autocomplete", pos, side)
                    .unwrap()
                    .len(),
            ])
        });
        assert_eq!(json!(data), query[1], "data at {pos}");
    }
    syntax
}

#[test]
fn direct_body_queries_match_pinned_css() {
    let mut rows = records();
    let meta = rows.next().unwrap();
    let samples: Vec<Vec<u16>> = serde_json::from_value(meta["samples"].clone()).unwrap();
    let style_keys: Vec<Vec<u16>> = serde_json::from_value(meta["styleKeys"].clone()).unwrap();
    let style = CssPropertySnapshot::from_style_keys(style_keys).extension();
    let mut fixed = HashMap::new();
    let parser = wrapper(css_language().clone());
    for row in rows {
        if let Some(key) = row["fixed"].as_str() {
            fixed.insert(key.to_owned(), row["options"].clone());
        }
        let Some(name) = row["name"].as_str() else {
            continue;
        };
        let mut lines = lines(&row);
        let padding = row["padding"].as_u64().unwrap() as usize;
        if padding != 0 {
            let prefix = "/*"
                .encode_utf16()
                .chain(std::iter::repeat_n(u16::from(b'x'), padding))
                .chain("*/".encode_utf16());
            lines[3].splice(..0, prefix);
        }
        let style = if name.starts_with("property snapshot") {
            style.clone()
        } else {
            Extension::default()
        };
        let state = state(
            &text(&lines),
            parser.clone(),
            Extension::group([css_completion_support(), style]),
        );
        if !row["snapshot"].is_null() {
            check_services(&state, css_language(), &row["snapshot"]);
        }
        check_query(&state, name, &row["query"], &samples, &fixed);
        if let Some(edit) = row["edit"].as_object() {
            let (from, to, insert): (usize, usize, Vec<u16>) =
                serde_json::from_value(edit["change"].clone()).unwrap();
            let change = Change::new(from..to, state.to_text(&insert).unwrap());
            let edited = TransactionPlan::new(ChangeSet::of(state.text().len(), [change]).unwrap())
                .apply(&state)
                .unwrap()
                .state;
            check_query(&edited, name, &edit["query"], &samples, &fixed);
            check_query(&state, name, &row["query"], &samples, &fixed);
        }
        if row["query"]["before"] == 0 {
            let pos = serde_json::from_value(row["query"]["pos"].clone()).unwrap();
            assert!(
                css_completion_source()(&state, pos, true)
                    .unwrap()
                    .is_none(),
                "{name}: manual query"
            );
        }
    }
}

#[test]
fn mounted_props_edits_and_support_switches_keep_old_snapshots() {
    let mut rows = records();
    let samples: Vec<Vec<u16>> =
        serde_json::from_value(rows.next().unwrap()["samples"].clone()).unwrap();
    let css = css_language();
    let alternate = LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
    let fold: LrUnitFold = Arc::new(|node, _| {
        Some(node.children().next()?.range().end + 1..node.children().next_back()?.range().start)
    });
    let indent: LrUnitIndent = Arc::new(|cx| Some(cx.base_indent()? + 4));
    let marked = css.with_node_props(&[
        LANGUAGE_DATA.add(move |node| node.is_top().then(|| Some(alternate.clone()))),
        UNIT_FOLD.add(move |node| (node.name() == "Block").then(|| Some(fold.clone()))),
        UNIT_INDENT.add(move |node| (node.name() == "Declaration").then(|| Some(indent.clone()))),
        style_tags([("StringLiteral", vec![HighlightTag::new("labelName")])]).unwrap(),
    ]);
    let no_data = css.with_node_props(&[LANGUAGE_DATA.add(|node| node.is_top().then_some(None))]);
    let slot = Compartment::new();
    let binding = Compartment::new();
    let mut rows = rows.filter(|row| row["step"].is_string());
    let initial = rows.next().unwrap();
    let stock = wrapper(css.clone());
    let registration = css_completion_support();
    let original = state(
        &text(&lines(&initial)),
        slot.of(stock.clone()),
        binding.of(registration.clone()),
    );
    let mut state = original.clone();
    let old = check_services(&original, css, &initial["snapshot"]);
    check_query(
        &original,
        "initial",
        &initial["query"],
        &samples,
        &HashMap::new(),
    );
    let selected = original
        .update(
            &ChangeSet::of(original.text().len(), []).unwrap(),
            Some(EditorSelection::single(6, 6)),
        )
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &old,
        &yaml_frontmatter_syntax_utf16(&selected).unwrap().unwrap()
    ));
    let mut previous_mode = "stock".to_owned();
    let mut previous_binding = true;
    for row in rows {
        let step = row["step"].as_str().unwrap();
        let mode = row["mode"].as_str().unwrap();
        let handle = match mode {
            "marked" => &marked,
            "noData" => &no_data,
            _ => css,
        };
        let ours = if step == "retained original" {
            &original
        } else {
            let change: Option<(usize, usize, Vec<u16>)> =
                serde_json::from_value(row["change"].clone()).unwrap();
            let changes = ChangeSet::of(
                state.text().len(),
                change.as_ref().map(|(from, to, insert)| {
                    Change::new(*from..*to, state.to_text(insert).unwrap())
                }),
            )
            .unwrap();
            let previous = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
            let mut plan = TransactionPlan::new(changes);
            if previous_mode != mode {
                plan.effects.push(slot.reconfigure(if mode == "stock" {
                    stock.clone()
                } else {
                    wrapper(handle.clone())
                }));
            }
            let binding_on = row["bindingOn"].as_bool().unwrap();
            if binding_on != previous_binding {
                plan.effects.push(binding.reconfigure(if binding_on {
                    registration.clone()
                } else {
                    Extension::default()
                }));
            }
            let updated = plan.apply(&state).unwrap();
            assert_eq!(
                updated.inverse.apply(updated.state.text()).unwrap(),
                *state.text(),
                "{step}"
            );
            let next = yaml_frontmatter_syntax_utf16(&updated.state)
                .unwrap()
                .unwrap();
            assert_eq!(
                Arc::ptr_eq(&previous, &next),
                previous_mode == mode && change.is_none(),
                "{step}"
            );
            state = updated.state;
            previous_mode = mode.to_owned();
            previous_binding = binding_on;
            &state
        };
        assert_eq!(ours.text(), &text(&lines(&row)), "{step}");
        check_services(ours, handle, &row["snapshot"]);
        check_query(ours, step, &row["query"], &samples, &HashMap::new());
    }
    assert!(Arc::ptr_eq(
        &old,
        &yaml_frontmatter_syntax_utf16(&original).unwrap().unwrap()
    ));
}

#[test]
fn completion_rejects_a_root_that_does_not_cover_the_body() {
    let doc = text(&[units("article {} ")]);
    let good = state(
        &doc,
        wrapper(css_language().clone()),
        css_completion_support(),
    );
    let source = css_completion_source();
    assert!(source(&good, 2, false).unwrap().is_some());
    assert!(source(&good, doc.len() + 1, true).unwrap().is_none());

    let short = YamlUnitFrontmatterLanguage::new(|input| css_language().parse_utf16(&input[..10]));
    let state = state(&doc, short.extension(), css_completion_support());
    // The stock facet still registers a source, but the tree does not cover the body.
    let sources = completion_sources_at(&state, 2).unwrap();
    assert_eq!(sources.len(), 1);
    assert!(Arc::ptr_eq(&sources[0], source));
    assert!(sources[0](&state, 2, false).unwrap().is_none());
}
