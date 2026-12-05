use std::sync::Arc;

use codemirror_language::lezer::SyntaxTree;
use codemirror_languages::{
    language::wast::{WastDocument, WastUnitSyntax, WastUnitViewport, wast_syntax_utf16},
    language_data::{NativeSyntax, SupportedDocument, attached_language_snapshot, wast_language},
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionPlan,
    },
};
use codemirror_syntax::{ParseError, SyntaxNode};
use serde_json::{Value, json};

struct Fixture {
    pin: Value,
    text: Text,
    start: usize,
    extra: usize,
}

impl Fixture {
    fn read() -> Self {
        let pin: Value =
            serde_json::from_str(include_str!("fixtures/wast_unit_structural_reuse.jsonl"))
                .unwrap();
        let number = |key: &str| serde_json::from_value::<usize>(pin[key].clone()).unwrap();
        let mut lines: Vec<Vec<u16>> = serde_json::from_value(pin["prefix"].clone()).unwrap();
        let [head, tail]: [Vec<u16>; 2] = serde_json::from_value(pin["body"].clone()).unwrap();
        let depth = number("depth");
        let start = number("start");
        let extra = number("extra");
        lines.push([vec![u16::from(b'('); depth], head].concat());
        lines.push([tail, vec![u16::from(b')'); depth]].concat());
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        assert_eq!(start, text.line(3).unwrap().range.start);
        Self {
            pin,
            text,
            start,
            extra,
        }
    }

    fn wrap(&self, from: usize, extra_close: usize) -> ChangeSet {
        let opens = vec![u16::from(b'('); self.extra];
        let closes = vec![u16::from(b')'); self.extra + extra_close];
        let len = self.text.len();
        ChangeSet::of(
            len,
            [
                Change::new(from..from, Text::from_lines(&[&opens]).unwrap()),
                Change::new(len..len, Text::from_lines(&[&closes]).unwrap()),
            ],
        )
        .unwrap()
    }
}

fn attach(text: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn syntax(state: &EditorState) -> Arc<WastUnitSyntax> {
    wast_syntax_utf16(state).unwrap().unwrap()
}

fn rows(tree: &SyntaxTree) -> Vec<(usize, &str, usize, usize)> {
    let mut pending = vec![(0, tree.raw().root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push((depth, node.name(), range.start, range.end));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn snapshot(tree: &SyntaxTree) -> Value {
    snapshot_rows(&rows(tree))
}

fn snapshot_rows(rows: &[(usize, &str, usize, usize)]) -> Value {
    let hash = serde_json::to_vec(rows)
        .unwrap()
        .into_iter()
        .fold(2_166_136_261_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
        });
    json!({"nodes": rows.len(),
        "errors": rows.iter().filter(|row| row.1 == "⚠").count(),
        "hash": hash, "leaf": rows.iter().find(|row| row.1 == "String")})
}

fn outer_app(tree: &SyntaxTree) -> SyntaxNode<'_> {
    let app = tree.raw().root().children().next_back().unwrap();
    assert_eq!(app.name(), "App");
    app
}

fn assert_shared(old: SyntaxNode<'_>, new: SyntaxNode<'_>, shift: usize) {
    let mut pending = vec![(old, new)];
    while let Some((old, new)) = pending.pop() {
        assert!(old.shares_record(new));
        let range = old.range();
        assert_eq!(new.range(), range.start + shift..range.end + shift);
        assert_eq!(old.children().len(), new.children().len());
        pending.extend(old.children().zip(new.children()));
    }
}

#[test]
fn synchronous_wrap_shares_the_pinned_shifted_app() {
    let fixture = Fixture::read();
    let language = wast_language().configure(None, Some("unit-wast"));
    let state = attach(&fixture.text, language.utf16_extension());
    let seed = syntax(&state);
    assert_eq!(snapshot(seed.tree()), fixture.pin["before"]);
    let next = state.update(&fixture.wrap(fixture.start, 0), None).unwrap();
    let hot = syntax(&next.state);
    let cold = language.parse_utf16(&next.state.text().to_units()).unwrap();
    assert_eq!(snapshot(&cold), fixture.pin["cold"]);
    assert_eq!(snapshot(hot.tree()), fixture.pin["wrapped"]);
    assert!(hot.language() == &language);
    assert_eq!(hot.parsed_to(), next.state.text().len());
    assert!(hot.complete());
    assert_eq!(hot.tree().raw().reused_subtrees(), 1);
    assert_eq!(hot.tree().reuse_stats(), Default::default());
    assert_eq!(hot.tree().reused_suffix_actions(), 0);

    let old = outer_app(seed.tree());
    let mut shifted = outer_app(hot.tree());
    assert!(!old.shares_record(shifted));
    for _ in 0..fixture.extra {
        shifted = shifted.children().nth(1).unwrap();
    }
    for (node, field) in [(old, "seedApp"), (shifted, "retainedApp")] {
        let range = node.range();
        assert_eq!(json!([range.start, range.end]), fixture.pin[field]);
    }
    assert_shared(old, shifted, fixture.extra);

    let restored = next.state.update(&next.inverse, None).unwrap().state;
    let restored = syntax(&restored);
    assert_eq!(restored.text(), &fixture.text);
    assert_eq!(rows(restored.tree()), rows(seed.tree()));
    assert_eq!(restored.tree().raw().reused_subtrees(), 1);
    assert_shared(old, outer_app(restored.tree()), 0);
    assert!(Arc::ptr_eq(&seed, &syntax(&state)));
    assert!(Arc::ptr_eq(&hot, &syntax(&next.state)));
    assert_eq!(snapshot(seed.tree()), fixture.pin["before"]);
    assert_eq!(snapshot(hot.tree()), fixture.pin["wrapped"]);
}

#[test]
fn early_split_and_failed_strict_graft_leave_no_reusable_proof() {
    let fixture = Fixture::read();
    let language = wast_language();
    let state = attach(&fixture.text, language.utf16_extension());
    let seed = syntax(&state);
    let hot_doc = fixture.wrap(fixture.start, 0).apply(&fixture.text).unwrap();
    for (from, extra_close) in [(fixture.start + 32, 0), (fixture.start, 1)] {
        // The first edit splits all recorded outer Apps. The second can graft,
        // but its extra close prevents strict LR from publishing that graft.
        let next = state
            .update(&fixture.wrap(from, extra_close), None)
            .unwrap();
        let recovered = syntax(&next.state);
        if extra_close == 0 {
            assert_eq!(recovered.text(), &hot_doc);
            assert_eq!(snapshot(recovered.tree()), fixture.pin["cold"]);
        }
        let cold = language.parse_utf16(&next.state.text().to_units()).unwrap();
        assert_eq!(rows(recovered.tree()), rows(&cold));
        assert_eq!(recovered.tree().raw().reused_subtrees(), 0);
        assert!(!recovered.tree().has_incremental_state());

        let repaired = next.state.update(&next.inverse, None).unwrap().state;
        let repaired = syntax(&repaired);
        assert_eq!(repaired.text(), &fixture.text);
        assert_eq!(rows(repaired.tree()), rows(seed.tree()));
        assert_eq!(repaired.tree().raw().reused_subtrees(), 0);
        assert!(!outer_app(seed.tree()).shares_record(outer_app(repaired.tree())));
    }
}

#[test]
fn strict_synchronous_wrap_matches_the_pinned_warm_edit() {
    let fixture = Fixture::read();
    let strict = wast_language().configure(Some(true), None);
    let state = attach(&fixture.text, strict.utf16_extension());
    let seed = syntax(&state);
    let changes = fixture.wrap(fixture.start, 0);
    let cold = changes.apply(&fixture.text).unwrap();
    assert!(matches!(strict.parse_utf16(&cold.to_units()),
        Err(ParseError::UnexpectedToken { offset, .. }) if json!(offset) == fixture.pin["strictOffset"]));

    assert!(matches!(
        EditorState::new_with_extensions(
            TextInput::Text(&cold),
            EditorSelection::single(0, 0),
            strict.utf16_extension(),
        ),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. }
        ))) if json!(offset) == fixture.pin["strictOffset"]
    ));

    let next = state.update(&changes, None).unwrap();
    let hot = syntax(&next.state);
    assert_eq!(snapshot(hot.tree()), fixture.pin["strictWarm"]);
    assert_eq!(hot.tree().raw().reused_subtrees(), 1);
    assert!(hot.language() == &strict);

    // A valid graft does not make an invalid suffix publishable.
    let invalid = fixture.wrap(fixture.start, 1);
    assert!(matches!(
        state.update(&invalid, None),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            _
        )))
    ));
    assert!(Arc::ptr_eq(&seed, &syntax(&state)));
    assert_eq!(snapshot(seed.tree()), fixture.pin["before"]);

    let restored = next.state.update(&next.inverse, None).unwrap().state;
    assert_eq!(rows(syntax(&restored).tree()), rows(seed.tree()));
    assert!(Arc::ptr_eq(&hot, &syntax(&next.state)));
}

// Compare original byte ranges on the CRLF projection to the fixture's UTF-16 ranges.
fn byte_snapshot(doc: &WastDocument) -> Value {
    let source = doc.text().as_str();
    let mut units = vec![None; source.len() + 1];
    let mut pos = 0;
    for (byte, ch) in source.char_indices() {
        units[byte] = Some(pos);
        if ch != '\r' {
            pos += ch.len_utf16();
        }
    }
    units[source.len()] = Some(pos);
    let mut pending = vec![(0, doc.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push((
            depth,
            node.kind().name(),
            units[range.start].unwrap(),
            units[range.end].unwrap(),
        ));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    snapshot_rows(&rows)
}

#[test]
fn strict_synchronous_byte_wrap_matches_the_pinned_warm_edit() {
    use codemirror_state::{Change, ChangeSet, EditorState, Transaction};

    let fixture = Fixture::read();
    // UTF-8 cannot store isolated surrogates. U+FFFD keeps each one's unit width.
    let lf = String::from_utf16_lossy(&fixture.text.to_units());
    let original = lf.replace('\n', "\r\n");
    let start = original.find("\r\n(").unwrap() + 2;
    let end = original.len();
    let strict = wast_language().configure(Some(true), Some("strict-byte-wast"));
    let mut state = EditorState::with_extensions(&original, strict.extension()).unwrap();
    let seed = attached_language_snapshot(&state).unwrap();
    fn wast(doc: &SupportedDocument) -> &WastDocument {
        let NativeSyntax::Wast(doc) = doc.syntax() else {
            panic!("expected attached WAST");
        };
        doc
    }
    assert_eq!(byte_snapshot(wast(&seed)), fixture.pin["before"]);

    let opens = "(".repeat(fixture.extra);
    let closes = ")".repeat(fixture.extra);
    let cold = format!(
        "{}{opens}{}{closes}",
        &original[..start],
        &original[start..]
    );
    // The pin's cut is in the opening parens, so only the prefix adds bytes.
    let offset = fixture.pin["strictOffset"].as_u64().unwrap() as usize + start - fixture.start;
    let cold_error = strict.parse(&cold).unwrap_err();
    assert!(matches!(cold_error, ParseError::UnexpectedToken { offset: at, .. } if at == offset));
    assert_eq!(
        EditorState::with_extensions(&cold, strict.extension()).unwrap_err(),
        ConfigurationError::StrictSyntax(cold_error)
    );

    let wrap = |closes: String| {
        Transaction::new(
            ChangeSet::new(vec![
                Change::new(start..start, &opens),
                Change::new(end..end, closes),
            ])
            .unwrap(),
        )
    };
    // If the suffix fails after a graft, report the ordinary cold strict error.
    assert_eq!(
        state.update(wrap(closes.clone() + ")")),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            cold_error
        )))
    );
    assert!(Arc::ptr_eq(
        &seed,
        &attached_language_snapshot(&state).unwrap()
    ));
    assert_eq!(state.text().as_str(), original);

    let edit = state.apply(wrap(closes)).unwrap().unwrap();
    let wrapped = attached_language_snapshot(&state).unwrap();
    assert_eq!(state.text().as_str(), cold);
    assert_eq!(byte_snapshot(wast(&wrapped)), fixture.pin["strictWarm"]);
    let string = wast(&wrapped)
        .nodes()
        .find(|node| node.kind().name() == "String")
        .unwrap();
    assert_eq!(
        string.range(),
        cold.find('"').unwrap()..cold.rfind('"').unwrap() + 1
    );
    assert!(std::ptr::eq(
        wast(&seed).root().node_type(),
        wast(&wrapped).root().node_type()
    ));

    state.update(Transaction::new(edit.inverse)).unwrap();
    let restored = attached_language_snapshot(&state).unwrap();
    assert_eq!(state.text().as_str(), original);
    assert_eq!(byte_snapshot(wast(&restored)), fixture.pin["before"]);
    assert_eq!(byte_snapshot(wast(&seed)), fixture.pin["before"]);
    assert_eq!(byte_snapshot(wast(&wrapped)), fixture.pin["strictWarm"]);
}

#[test]
fn viewport_modes_do_not_reuse_a_shifted_app() {
    let fixture = Fixture::read();
    let language = wast_language();
    let changes = fixture.wrap(fixture.start, 0);
    for stop in [fixture.start + 32, fixture.text.len()] {
        let slot = Compartment::new();
        let state = attach(&fixture.text, slot.of(language.viewport_extension_utf16()));
        let published = WastUnitViewport::default()
            .force(&state, stop, 4 * fixture.text.len())
            .unwrap()
            .unwrap()
            .state;
        let seed = syntax(&published);
        assert_eq!(seed.complete(), stop == fixture.text.len());
        assert!(!seed.tree().has_incremental_state());
        let mut plan = TransactionPlan::new(changes.clone());
        plan.effects
            .push(slot.reconfigure(language.utf16_extension()));
        let sync = plan.apply(&published).unwrap().state;
        let tree = syntax(&sync);
        assert_eq!(snapshot(tree.tree()), fixture.pin["cold"]);
        assert_eq!(tree.tree().raw().reused_subtrees(), 0);
        assert!(Arc::ptr_eq(&seed, &syntax(&published)));
    }
}
