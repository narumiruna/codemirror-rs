use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Text, Transaction,
    language::{
        HighlightSpan, HighlightTag, TagModifier,
        java::{JavaDocument, JavaTop},
        lezer::{SyntaxTree, style_tags},
    },
    language_data::{JavaLanguage, NativeSyntax, attached_language_snapshot, java_language},
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_style_tags.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn stock(row: &Value) -> JavaLanguage {
    let top = match row["top"].as_str().unwrap() {
        "Program" => JavaTop::Program,
        "ClassContent" => JavaTop::ClassContent,
        name => panic!("unknown Java top: {name}"),
    };
    java_language().configure(Some(top), row["strict"].as_bool(), None)
}

fn configured(stock: &JavaLanguage) -> JavaLanguage {
    let tag = |name| vec![HighlightTag::new(name)];
    stock.with_node_props(&[style_tags([
        ("Program ClassContent", tag("content")),
        ("ClassBody/...", tag("emphasis")),
        ("MethodDeclaration/...", tag("meta")),
        (
            "MethodInvocation/*/Identifier",
            vec![HighlightTag::new("propertyName").with_modifier(TagModifier::Function)],
        ),
        (
            "ArgumentList!",
            vec![
                HighlightTag::new("string"),
                HighlightTag::new("string").with_modifier(TagModifier::Special),
            ],
        ),
        ("LineComment", vec![]),
    ])
    .unwrap()])
}

fn tag_names(tags: &[HighlightTag]) -> Vec<String> {
    tags.iter()
        .map(|tag| {
            let mut name = tag.name().to_owned();
            for modifier in tag.modifiers() {
                name.push_str(&format!(".{modifier:?}").to_ascii_lowercase());
            }
            name
        })
        .collect()
}

fn rules(tree: &SyntaxTree) -> Value {
    let mut result = Vec::new();
    let mut pending = vec![(tree.root(), Vec::new())];
    while let Some((node, mut ancestors)) = pending.pop() {
        if let Some(rule) = node.style_tags(&ancestors) {
            let range = node.range();
            result.push(json!([
                node.term(),
                range.start,
                range.end,
                tag_names(rule.tags),
                rule.opaque,
                rule.inherit
            ]));
        }
        ancestors.push(node.name());
        pending.extend(
            node.children()
                .rev()
                .map(|child| (child, ancestors.clone())),
        );
    }
    json!(result)
}

fn spans<'a>(highlights: impl Iterator<Item = HighlightSpan<'a>>) -> Vec<(usize, usize, String)> {
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for span in highlights {
        let style = tag_names(span.tags).join(" ");
        if let Some(last) = runs.last_mut()
            && last.1 == span.range.start
            && last.2 == style
        {
            last.1 = span.range.end;
        } else {
            runs.push((span.range.start, span.range.end, style));
        }
    }
    runs
}

#[test]
fn raw_java_style_rules_match_the_pin_at_both_roots() {
    for row in cases() {
        let source = row["source"].as_str().unwrap();
        let after = row["after"].as_str().unwrap();
        let stock = stock(&row);
        let configured = configured(&stock);
        for (key, language, text) in [
            ("rawStock", &stock, source),
            ("rawConfigured", &configured, source),
            ("rawRepaired", &configured, after),
        ] {
            let tree = language.parse(text).unwrap();
            assert_eq!(tree.root().term(), language.top().term());
            assert_eq!(rules(&tree), row[key]["rules"], "{} {key}", row["name"]);
        }
        let raw = match stock.top() {
            JavaTop::Program => JavaDocument::parse(Text::new(source)),
            JavaTop::ClassContent => JavaDocument::parse_class_content(Text::new(source)),
        };
        let paint = spans(raw.highlights(0..source.len()).unwrap());
        assert_eq!(json!(paint), row["rawStock"]["spans"], "{}", row["name"]);
    }
}

fn check_editor(doc: &JavaDocument, row: &Value, key: &str, text: &str, top: JavaTop) {
    assert_eq!(doc.text().as_str(), text);
    assert_eq!(doc.root().term(), top.term());
    let paint = spans(doc.highlights(0..text.len()).unwrap());
    assert_eq!(json!(paint), row[key], "{} {key}", row["name"]);

    // A clipped query uses original bytes and may start or stop inside a span.
    let glyph = text.find('😀').unwrap();
    let clip = glyph..glyph + '😀'.len_utf8();
    let clipped = paint.into_iter().filter_map(|(from, to, style)| {
        let from = from.max(clip.start);
        let to = to.min(clip.end);
        (from < to).then_some((from, to, style))
    });
    assert!(
        spans(doc.highlights(clip.clone()).unwrap())
            .into_iter()
            .eq(clipped)
    );
    assert_eq!(doc.highlights(glyph..glyph).unwrap().count(), 0);
    assert!(doc.highlights(glyph + 1..text.len()).is_none());
}

#[test]
fn attached_java_styles_follow_configured_rows_through_edits_and_parser_swaps() {
    for row in cases() {
        let source = row["source"].as_str().unwrap();
        let after = row["after"].as_str().unwrap();
        let stock = stock(&row);
        let configured = configured(&stock);
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(source, slot.of(stock.extension())).unwrap();
        let initial = attached_language_snapshot(&state).unwrap();
        state
            .update(Transaction::default().with_effects([slot.reconfigure(configured.extension())]))
            .unwrap();
        let styled = attached_language_snapshot(&state).unwrap();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
        state.update(Transaction::new(changes)).unwrap();
        let edited = attached_language_snapshot(&state).unwrap();
        state
            .update(Transaction::default().with_effects([slot.reconfigure(stock.extension())]))
            .unwrap();
        let restored = attached_language_snapshot(&state).unwrap();

        for (snapshot, key, text, recovered) in [
            (initial, "editorStock", source, row["recovered"] == true),
            (styled, "editorConfigured", source, row["recovered"] == true),
            (edited, "editorEdited", after, false),
            (restored, "editorRestored", after, false),
        ] {
            let NativeSyntax::Java(doc) = snapshot.syntax() else {
                panic!("expected attached Java syntax");
            };
            assert_eq!(doc.is_recovered(), recovered, "{} {key}", row["name"]);
            // Query retained snapshots only after editing and restoring stock.
            check_editor(doc, &row, key, text, stock.top());
        }
    }
}
