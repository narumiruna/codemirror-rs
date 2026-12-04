use std::sync::Arc;

use codemirror_languages::{
    language::{
        html::{html_language, html_syntax_utf16},
        lezer::{ISOLATE, Isolation},
        vue::{VueExpressionKind, vue_syntax_utf16, vue_utf16_extension},
    },
    language_data::NativeLanguage,
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
    TransactionPlan,
};

fn units(source: &str) -> Vec<u16> {
    source.encode_utf16().collect()
}

fn state(text: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

#[test]
fn synchronously_mounts_typed_vue_and_html_without_projecting_units() {
    let mut line = units("<Panel :label=\"");
    let directive_start = line.len();
    let directive = [vec![96, 0xd800], units("😀\r\n"), vec![0xdc00, 96]].concat();
    line.extend(&directive);
    line.extend(units("\" data-x=\"{{ noMount }}\" />"));
    line.push(0xdc00);
    let content_start = line.len();
    line.extend(units("{{ '😀'"));
    let interpolation_start = content_start + 2;
    let script_body = "const s = '{{ ignored }}';";
    let style_body = "p { color: red }";
    let mut next = units("+ '😀' }}{{}}");
    let content_end = line.len() + 1 + next.len();
    next.extend(units(&format!(
        "<script>{script_body}</script><style>{style_body}</style>"
    )));
    let interpolation = units(" '😀'\n+ '😀' ");
    let text = Text::from_lines(&[&line, &next]).unwrap();
    let state = state(&text, vue_utf16_extension());
    assert!(html_syntax_utf16(&state).unwrap().is_none());
    let snapshot = vue_syntax_utf16(&state).unwrap().unwrap();
    let host = snapshot.host();
    assert_eq!(host.text(), &text);
    assert_eq!(host.tree().root().range(), 0..text.len());
    assert_eq!(
        host.tree().root().language_id(),
        Some(NativeLanguage::Html.highlight_id())
    );
    assert!(host.tree().root().children().any(|node| {
        node.children()
            .any(|child| child.name() == "SelfClosingTag")
    }));
    assert_eq!(host.mounts().len(), 2);
    for (mount, (root, source)) in host
        .mounts()
        .iter()
        .zip([("Script", script_body), ("StyleSheet", style_body)])
    {
        assert_eq!(mount.tree().root().name(), root);
        assert_eq!(mount.tree().root().range(), 0..mount.range().len());
        assert_eq!(mount.text().to_units(), units(source));
        assert!(mount.data_facet().is_some());
    }

    let [attribute, content] = snapshot.templates() else {
        panic!(
            "unexpected Vue mounts: {:?}",
            snapshot
                .templates()
                .iter()
                .map(|m| (m.range(), text.slice(m.range()).unwrap().to_units()))
                .collect::<Vec<_>>()
        )
    };
    assert_eq!(
        attribute.range(),
        directive_start - 8..directive_start + directive.len() + 1
    );
    assert_eq!(content.range(), content_start..content_end);
    for (mount, root) in [(attribute, "Attribute"), (content, "Content")] {
        assert_eq!(mount.tree().root().name(), root);
        assert_eq!(mount.tree().root().range(), 0..mount.range().len());
        assert_eq!(
            mount.tree().root().language_id(),
            Some(NativeLanguage::Vue.highlight_id())
        );
        assert!(mount.tree().root().node_type().unwrap().is_top());
        assert_eq!(mount.expressions().len(), 1);
    }
    assert!(attribute.tree().root().children().any(|node| {
        node.name() == "ScriptAttributeValue" && node.prop(&ISOLATE) == Some(&Some(Isolation::Auto))
    }));
    for (mount, kind, start, expected) in [
        (
            attribute,
            VueExpressionKind::Directive,
            directive_start,
            directive,
        ),
        (
            content,
            VueExpressionKind::Interpolation,
            interpolation_start,
            interpolation,
        ),
    ] {
        let expression = &mount.expressions()[0];
        assert_eq!(expression.kind(), kind);
        assert_eq!(expression.range(), start..start + expected.len());
        assert_eq!(text.slice(expression.range()).unwrap().to_units(), expected);
        let root = expression.tree().root();
        assert_eq!(root.name(), "SingleExpression");
        assert_eq!(root.range(), 0..expected.len());
        assert!(root.node_type().unwrap().is_top());
        assert!(root.node_type().unwrap().data_facet().is_some());
    }

    let empty = || ChangeSet::of(text.len(), []).unwrap();
    let unchanged = TransactionPlan::new(empty()).apply(&state).unwrap().state;
    assert!(Arc::ptr_eq(
        &snapshot,
        &vue_syntax_utf16(&unchanged).unwrap().unwrap()
    ));

    // Remove the low half of the original pair, not a Unicode character.
    let deleted = directive_start + 3;
    let change = Change::new(deleted..deleted + 1, Text::default());
    let edited = TransactionPlan::new(ChangeSet::of(text.len(), [change]).unwrap())
        .apply(&state)
        .unwrap()
        .state;
    let updated = vue_syntax_utf16(&edited).unwrap().unwrap();
    assert!(!Arc::ptr_eq(&snapshot, &updated));
    let after = &updated.templates()[0].expressions()[0];
    let before = &attribute.expressions()[0];
    assert_eq!(after.range(), before.range().start..before.range().end - 1);
    assert_eq!(
        &edited.text().to_units()[deleted - 2..deleted],
        &[0xd800, 0xd83d]
    );
    assert_eq!(snapshot.host().text(), &text);
}

#[test]
fn attaches_only_for_the_winning_language_and_publishes_selected_recovery() {
    let input = units("{{ '😀' ");
    let text = Text::from_lines(&[&input]).unwrap();
    let slot = Compartment::new();
    let state = state(
        &text,
        Extension::group([
            slot.of(html_language().utf16_extension()),
            vue_utf16_extension(),
        ]),
    );
    assert!(html_syntax_utf16(&state).unwrap().is_some());
    assert!(vue_syntax_utf16(&state).unwrap().is_none());
    let mut update = TransactionPlan::new(ChangeSet::of(text.len(), []).unwrap());
    update.effects.push(slot.reconfigure(Extension::default()));
    let next = update.apply(&state).unwrap().state;
    assert!(html_syntax_utf16(&next).unwrap().is_none());
    let vue = vue_syntax_utf16(&next).unwrap().unwrap();
    let template = &vue.templates()[0];
    assert_eq!(template.range(), 0..input.len());
    let interpolation = template.tree().root().children().next().unwrap();
    let error = interpolation.children().next_back().unwrap();
    assert!(error.is_error());
    assert_eq!(error.range(), input.len()..input.len());
    assert_eq!(template.expressions()[0].range(), 2..input.len());
}
