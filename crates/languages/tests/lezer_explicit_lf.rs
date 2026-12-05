use std::{ops::Range, sync::Arc};

use codemirror_commands::commands::cursor_char_forward_logical;
use codemirror_languages::{
    language::{HighlightSpan, lezer::ParseError, lezer_grammar::LezerDocument},
    language_data::{
        NativeSyntax, SupportedDocument, attached_language_snapshot, lezer_language,
        viewport::LrViewportExt,
    },
};
use codemirror_state::{
    Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorSelection, EditorState,
    Extension, LINE_SEPARATOR, Transaction,
};
use codemirror_view::view::{EditorView, Viewport};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_explicit_lf.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn line_separator(separator: Option<&str>) -> Extension {
    separator.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()))
}

fn lezer(snapshot: &SupportedDocument) -> &LezerDocument {
    let NativeSyntax::LezerGrammar(doc) = snapshot.syntax() else {
        panic!("missing Lezer grammar syntax");
    };
    doc
}

fn comments<'a>(highlights: impl Iterator<Item = HighlightSpan<'a>>) -> Vec<[usize; 2]> {
    highlights
        .filter(|span| span.tags.iter().any(|tag| tag.name() == "lineComment"))
        .map(|span| [span.range.start, span.range.end])
        .collect()
}

fn row(name: &str, range: Range<usize>) -> Value {
    json!([name, range.start, range.end])
}

fn error(error: ParseError) -> Value {
    let ParseError::UnexpectedToken { offset, .. } = error else {
        panic!("unexpected parse error: {error:?}");
    };
    json!({"offset": offset})
}

fn sync_snapshot(state: Result<EditorState, EditError>, source: &str) -> Value {
    match state {
        Ok(state) => {
            assert_eq!(state.text().as_str(), source);
            let snapshot = attached_language_snapshot(&state).unwrap();
            let doc = lezer(&snapshot);
            let nodes: Vec<_> = doc
                .nodes()
                .map(|node| row(node.kind().name(), node.range()))
                .collect();
            json!({"nodes": nodes, "comments": comments(doc.highlights(0..source.len()).unwrap())})
        }
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(err))) => error(err),
        Err(err) => panic!("unexpected editor error: {err:?}"),
    }
}

fn viewport_snapshot(state: EditorState, source: &str) -> Value {
    assert_eq!(state.text().as_str(), source);
    let mut view = EditorView::<()>::new(state);
    match view.ensure_lezer_syntax_tree(source.len(), 8192) {
        Ok(Some(_)) => {
            assert!(view.force_lezer_parsing(source.len(), 0).unwrap());
            let tree = view.lezer_syntax_tree(source.len()).unwrap();
            let mut pending = vec![tree.tree.root()];
            let mut nodes = Vec::new();
            while let Some(node) = pending.pop() {
                nodes.push(row(node.name(), node.range()));
                pending.extend(node.children().rev());
            }
            json!({"nodes": nodes, "comments": comments(view.lezer_viewport_highlights(0..source.len()).unwrap())})
        }
        Err(err) => error(err),
        other => panic!("unexpected viewport result: {other:?}"),
    }
}

#[test]
fn native_raw_sync_and_viewport_match_pinned_lezer_line_policy() {
    check_snapshots(true);
}

#[test]
fn structured_text_remains_a_control_for_both_attachments() {
    check_snapshots(false);
}

fn check_snapshots(raw: bool) {
    for case in fixtures().filter(|case| case["strict"].is_boolean()) {
        let source = case["source"].as_str().unwrap();
        let separator = case["separator"].as_str();
        let strict = case["strict"].as_bool().unwrap();
        let lang = lezer_language().configure(Some(strict), None);
        let open = |attachment| {
            let extensions = Extension::group([attachment, line_separator(separator)]);
            if raw {
                EditorState::with_extensions(source, extensions).map_err(EditError::from)
            } else {
                EditorState::create(source, None, extensions)
            }
        };
        let (text, expected) = if raw {
            (source, &case["raw"])
        } else {
            (case["storedSource"].as_str().unwrap(), &case["stored"])
        };
        let sync = sync_snapshot(open(lang.extension()), text);
        let viewport = viewport_snapshot(open(lang.viewport_extension().unwrap()).unwrap(), text);
        assert_eq!(
            sync, *expected,
            "sync: {source:?}, {separator:?}, strict={strict}"
        );
        assert_eq!(
            viewport, *expected,
            "viewport: {source:?}, {separator:?}, strict={strict}"
        );
    }
}

#[test]
fn strict_explicit_lf_edits_are_atomic_with_or_without_parser_reconfigure() {
    for case in fixtures().filter(|case| case["reconfigure"].is_boolean()) {
        let source = case["source"].as_str().unwrap();
        let insert = case["insert"].as_str().unwrap();
        let from = case["from"].as_u64().unwrap() as usize;
        let stock = lezer_language();
        let strict = stock.configure(Some(true), None);
        let slot = Compartment::new();
        let reconfigure = case["reconfigure"].as_bool().unwrap();
        let first = if reconfigure {
            stock.extension()
        } else {
            strict.extension()
        };
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([slot.of(first), line_separator(Some("\n"))]),
        )
        .unwrap();
        let prior = attached_language_snapshot(&state).unwrap();

        let changes = ChangeSet::single(Change::new(from..from, insert)).unwrap();
        let mut edit = Transaction::new(changes);
        if reconfigure {
            edit = edit.with_effects([slot.reconfigure(strict.extension())]);
        }
        let Err(EditError::Configuration(ConfigurationError::StrictSyntax(err))) =
            state.update(edit)
        else {
            panic!("strict state accepted escaped CRLF (reconfigure={reconfigure})");
        };
        assert_eq!(error(err), case["result"]);
        assert_eq!(state.text().as_str(), source);
        assert!(Arc::ptr_eq(
            &prior,
            &attached_language_snapshot(&state).unwrap()
        ));
    }
}

#[test]
fn switching_between_explicit_policies_replaces_sync_and_viewport_publications() {
    let source = format!("//x\r\n{}", "R {}\r\n".repeat(1000));
    let lang = lezer_language();
    let slot = Compartment::new();
    let extensions =
        |attachment| Extension::group([attachment, slot.of(line_separator(Some("\r\n")))]);
    let mut state =
        EditorState::with_extensions(source.clone(), extensions(lang.extension())).unwrap();
    let mut view = EditorView::<()>::new(
        EditorState::with_extensions(
            source.clone(),
            extensions(lang.viewport_extension().unwrap()),
        )
        .unwrap(),
    );
    let comment = |doc: &LezerDocument| doc.root().children().next().unwrap().range();
    let sync_old = attached_language_snapshot(&state).unwrap();
    let view_old = view.lezer_syntax_tree(0).unwrap();
    let range = 0..5000;
    let geometry = Viewport::new(view.state().text(), range.clone(), [range]).unwrap();
    view.set_viewport_geometry(geometry).unwrap();
    let mut ticket = view.lezer_idle_work().unwrap();

    for (separator, end) in [("\n", 4), ("\r\n", 3)] {
        let change = Transaction::default()
            .with_effects([slot.reconfigure(line_separator(Some(separator)))]);
        state.update(change.clone()).unwrap();
        view.update(change, (), |_| (None, ())).unwrap();

        assert_eq!(
            comment(lezer(&attached_language_snapshot(&state).unwrap())),
            0..end
        );
        assert_eq!(
            view.lezer_syntax_tree(0)
                .unwrap()
                .tree
                .root()
                .children()
                .next()
                .unwrap()
                .range(),
            0..end
        );
        assert!(view.run_lezer_idle(&ticket, 0).unwrap().is_none());
        ticket = view.lezer_idle_work().unwrap();
        assert_eq!(state.text().as_str(), source);
        assert_eq!(view.state().text().as_str(), source);
    }

    assert_eq!(comment(lezer(&sync_old)), 0..3);
    assert_eq!(
        view_old.tree.root().children().next().unwrap().range(),
        0..3
    );
}

#[test]
fn explicit_lf_preserves_native_crlf_caret_geometry() {
    let mut state = EditorState::with_extensions(
        "//x\r\nR {}",
        Extension::group([lezer_language().extension(), line_separator(Some("\n"))]),
    )
    .unwrap();
    assert_eq!(state.text().line(1).unwrap().range.end, 3);
    state.set_selection(EditorSelection::single(3, 3)).unwrap();
    let step = cursor_char_forward_logical(&state).unwrap().unwrap();
    state.update(step).unwrap();
    assert_eq!(state.selection().main().head(), 5);
}
