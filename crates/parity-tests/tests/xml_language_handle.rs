use std::{ops::Range, ptr, sync::Arc};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorState, Extension,
    Text, Transaction,
    language::{
        BidiIsolateOptions, HighlightSpan, HighlightTag, LanguageData, TagModifier,
        lezer::{
            CLOSED_BY, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeProp, NodeType,
            OPENED_BY, style_tags,
        },
        xml::XmlDocument,
    },
    language_data::{
        NativeLanguage, NativeSyntax, XmlLanguage, attached_language_snapshot, xml_language,
    },
    view::{Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_language_handle.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn direction(row: &NodeType) -> Option<&'static str> {
    row.prop(&ISOLATE).copied().flatten().map(|dir| match dir {
        Isolation::Auto => "auto",
        Isolation::Ltr => "ltr",
        Isolation::Rtl => "rtl",
    })
}

fn node(row: &NodeType, range: Range<usize>, marker: &NodeProp<String>) -> Value {
    json!([
        row.term(),
        range.start,
        range.end,
        direction(row),
        row.prop(marker)
    ])
}

fn colors<'a>(spans: impl Iterator<Item = HighlightSpan<'a>>) -> Value {
    let mut spans_out: Vec<(usize, usize, String)> = Vec::new();
    for span in spans {
        let tags = span.tags.iter().map(tag_name).collect::<Vec<_>>().join(" ");
        if let Some(last) = spans_out.last_mut()
            && last.1 == span.range.start
            && last.2 == tags
        {
            last.1 = span.range.end;
        } else {
            spans_out.push((span.range.start, span.range.end, tags));
        }
    }
    json!(spans_out)
}

fn tag_name(tag: &HighlightTag) -> String {
    if tag.modifiers().contains(&TagModifier::Special) {
        format!("{}.special", tag.name())
    } else {
        tag.name().to_owned()
    }
}

fn configured(
    styled: &XmlLanguage,
    mode: &str,
    facet: &LanguageFacet,
    marker: &NodeProp<String>,
) -> XmlLanguage {
    match mode {
        "stock" => xml_language().clone(),
        "styled" => styled.clone(),
        "replaced" | "removed" => {
            let replacement = (mode == "replaced").then(|| facet.clone());
            let mode = mode.to_owned();
            styled.with_node_props(&[
                LANGUAGE_DATA.add(move |row| row.is_top().then(|| replacement.clone())),
                marker.add(move |row| row.is_top().then(|| mode.clone())),
            ])
        }
        _ => unreachable!(),
    }
}

fn attached_rows(state: &EditorState) -> Value {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Xml(doc) = snapshot.syntax() else {
        panic!("expected XML");
    };
    let mut pending = vec![doc.root()];
    let mut rows = Vec::new();
    while let Some(node) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            node.node_type().unwrap().term(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev());
    }
    json!(rows)
}

#[test]
fn adjacent_unfinished_tags_recover_nested_elements_and_keep_context_on_edit() {
    let xml = xml_language();
    for row in rows("adjacent") {
        let source = row["source"].as_str().unwrap();
        let raw = xml.parse(source).unwrap();
        let mut pending = vec![raw.root()];
        let mut terms = Vec::new();
        while let Some(node) = pending.pop() {
            let range = node.range();
            terms.push(json!([node.term(), range.start, range.end]));
            pending.extend(node.children().rev());
        }
        assert_eq!(json!(terms), row["raw"], "{source:?}");

        let mut state = EditorState::with_extensions(source, xml.extension()).unwrap();
        let previous = state.clone();
        assert_eq!(attached_rows(&state), row["before"], "{source:?}");
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        state
            .update(Transaction::new(
                ChangeSet::single(Change::new(at..at + 1, ">")).unwrap(),
            ))
            .unwrap();
        assert_eq!(state.text().as_str(), row["repaired"].as_str().unwrap());
        assert_eq!(attached_rows(&state), row["after"], "{source:?}");
        assert_eq!(attached_rows(&previous), row["before"], "{source:?}");
    }
}

#[test]
fn stock_xml_language_rows_match_all_pinned_terms() {
    let lang = xml_language();
    let types: Vec<_> = lang
        .node_types()
        .map(|ty| {
            json!([
                ty.term(),
                ty.name(),
                ty.is_top(),
                ty.is_error(),
                ty.is_skipped(),
                ty.is_anonymous(),
                ty.prop(&CLOSED_BY),
                ty.prop(&OPENED_BY),
                direction(ty),
            ])
        })
        .collect();
    assert_eq!(json!(types), rows("rows").next().unwrap()["types"]);
    assert!(ptr::eq(
        NativeLanguage::Xml.support().xml_language().unwrap(),
        lang
    ));
}

#[test]
fn configured_rows_and_styles_survive_edits_and_data_reconfiguration() {
    let marker = NodeProp::<String>::new();
    let alternate = LanguageFacet::new(Some(
        LanguageData::default().with("probe", "alternate default"),
    ));
    let styled = xml_language()
        .with_node_props(&[
            ISOLATE.add(|ty| match ty.name() {
                "OpenTag" => Some(None),
                "AttributeValue" => Some(Some(Isolation::Rtl)),
                "Comment" => Some(Some(Isolation::Ltr)),
                _ => None,
            }),
            style_tags([
                ("TagName", vec![HighlightTag::new("keyword")]),
                ("AttributeValue!", vec![HighlightTag::new("string")]),
                ("Comment", vec![]),
            ])
            .unwrap(),
        ])
        .configure(None, Some("configured-xml"));
    let data = |state: &EditorState| state.language_data_at::<&str>("probe", 1, Assoc::After);
    for row in rows("configured") {
        let mode = row["mode"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let lang = configured(&styled, mode, &alternate, &marker);
        let types: Vec<_> = lang.node_types().collect();
        let raw = lang.parse(source).unwrap();
        let mut pending = vec![(raw.root(), Vec::new())];
        let mut nodes = Vec::new();
        let mut rules = Vec::new();
        while let Some((n, mut ancestors)) = pending.pop() {
            let ty = n.node_type().unwrap();
            assert!(ptr::eq(ty, types[usize::from(n.term())]));
            let range = n.range();
            if let Some(rule) = n.style_tags(&ancestors) {
                rules.push(json!([
                    n.term(),
                    range.start,
                    range.end,
                    rule.tags.iter().map(tag_name).collect::<Vec<_>>(),
                    rule.opaque,
                    rule.inherit
                ]));
            }
            nodes.push(node(ty, range, &marker));
            ancestors.push(n.name());
            pending.extend(n.children().rev().map(|child| (child, ancestors.clone())));
        }
        assert_eq!(
            json!({"nodes": nodes, "rules": rules}),
            row["raw"],
            "{mode}"
        );
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                lang.extension(),
                xml_language().data(LanguageData::default().with("probe", "stock")),
                slot.of(alternate.of(LanguageData::default().with("probe", "alternate"))),
            ]),
        )
        .unwrap();
        let original = attached_language_snapshot(&state).unwrap();
        let observe = |state: &EditorState| {
            let snapshot = attached_language_snapshot(state).unwrap();
            let NativeSyntax::Xml(doc) = snapshot.syntax() else {
                panic!("expected XML")
            };
            check_marks(doc);
            let nodes: Vec<_> = doc
                .nodes()
                .map(|n| {
                    let ty = n.node_type().unwrap();
                    assert!(ptr::eq(ty, types[usize::from(ty.term())]));
                    node(ty, n.range(), &marker)
                })
                .collect();
            let regions: Vec<_> = xml_language()
                .find_regions(state)
                .into_iter()
                .map(|r| [r.start, r.end])
                .collect();
            json!({"name": XmlLanguage::active_name(state).as_deref(), "nodes": nodes,
                "active": xml_language().is_active_at(state, 1, Assoc::After),
                "regions": regions, "data": data(state), "colors": colors(doc.highlights(0..doc.text().len()).unwrap())})
        };
        assert_eq!(observe(&state), row["before"], "{mode}");
        let retained = state.clone();
        let at = source.find('😀').unwrap();
        let edit = ChangeSet::single(Change::new(at..at + 4, "𐀀é")).unwrap();
        state.update(Transaction::new(edit)).unwrap();
        assert_eq!(state.text().as_str(), row["sourceAfter"].as_str().unwrap());
        assert_eq!(observe(&state), row["after"], "{mode}");
        assert_eq!(observe(&retained), row["before"], "{mode}");
        let mut without_data = retained;
        without_data
            .update(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
            .unwrap();
        assert!(Arc::ptr_eq(
            &attached_language_snapshot(&without_data).unwrap(),
            &original
        ));
        assert_eq!(json!(data(&without_data)), row["withoutData"], "{mode}");
    }
}

fn check_marks(doc: &XmlDocument) {
    let set = doc
        .bidi_isolate_marks(
            &Viewport::complete(doc.text()),
            BidiIsolateOptions {
                always_isolate: true,
                ..BidiIsolateOptions::default()
            },
        )
        .unwrap();
    let mut actual: Vec<_> = set
        .iter(0)
        .map(|mark| (mark.from, mark.to, mark.value.bidi_direction()))
        .collect();
    let mut expected: Vec<_> = doc
        .nodes()
        .filter_map(|n| {
            let dir = match direction(n.node_type()?)? {
                "auto" => None,
                "ltr" => Some(Direction::Ltr),
                "rtl" => Some(Direction::Rtl),
                _ => unreachable!(),
            };
            Some((n.range().start, n.range().end, dir))
        })
        .collect();
    actual.sort_by_key(|row| (row.0, row.1));
    expected.sort_by_key(|row| (row.0, row.1));
    assert_eq!(actual, expected);
}

#[test]
fn strict_xml_matches_pinned_acceptance_and_rejects_atomically() {
    let strict = xml_language().configure(Some(true), Some("strict-xml"));
    for row in rows("strict") {
        let source = row["source"].as_str().unwrap();
        let ok = row["ok"].as_bool().unwrap();
        assert_eq!(strict.parse(source).is_ok(), ok, "{source:?}");
        assert_eq!(
            EditorState::with_extensions(source, strict.extension()).is_ok(),
            ok,
            "{source:?}"
        );
    }
    let mut state = EditorState::create_from_text(
        Text::new("<root>\r\n<a/>\r\n</root>"),
        None,
        strict.extension(),
    )
    .unwrap();
    let before = attached_language_snapshot(&state).unwrap();
    let change = ChangeSet::single(Change::new(10..12, " attr=>")).unwrap();
    assert!(matches!(
        state.update(Transaction::new(change)),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            _
        )))
    ));
    assert_eq!(state.text(), before.text());
    assert!(Arc::ptr_eq(
        &attached_language_snapshot(&state).unwrap(),
        &before
    ));
    let change = ChangeSet::single(Change::new(9..10, "子")).unwrap();
    state.update(Transaction::new(change)).unwrap();
    assert_eq!(state.text().as_str(), "<root>\r\n<子/>\r\n</root>");
}
