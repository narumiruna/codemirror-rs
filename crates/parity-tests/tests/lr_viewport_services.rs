use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text,
    autocomplete::brackets::{close_brackets, insert_bracket},
    language::{
        IndentOptions,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
    },
    language_data::{NativeLanguage, cpp_language, go_language},
    view::{EditorView, LrViewportExt},
};

#[test]
fn cpp_viewport_services_do_not_use_a_private_stage_or_an_uncovered_endpoint() {
    let source = format!(
        "void f() {{\r\n{}  auto s = R\"tag(😀 text)tag\";\r\n}}",
        "  int value;\r\n".repeat(460)
    );
    check_services(
        &source,
        "  auto s",
        "\"",
        NativeLanguage::Cpp,
        cpp_language().viewport_extension(),
    );
}

#[test]
fn go_viewport_services_also_require_a_published_prefix() {
    let source = format!(
        "package p\r\nfunc f() {{\r\n{}  s := `😀 text`\r\n}}",
        "  var value int\r\n".repeat(420)
    );
    check_services(
        &source,
        "  s :=",
        "`",
        NativeLanguage::Go,
        go_language().viewport_extension(),
    );
}

fn check_services(
    source: &str,
    tail: &str,
    key: &str,
    language: NativeLanguage,
    extension: Extension,
) {
    let len = source.len();
    let opening = source.find('{').unwrap();
    let open_line = source[..opening].rfind('\n').map_or(0, |at| at + 1);
    let line = source.find(tail).unwrap();
    let quote = source.find('😀').unwrap() + '😀'.len_utf8();
    let extension = Extension::group([
        extension,
        close_brackets(),
        bracket_matching(BracketMatchingOptions::default()),
    ]);
    let state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(quote, quote)),
        extension,
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let prefix = view.lr_syntax_tree(language, opening).unwrap();
    assert!(!prefix.complete && prefix.parsed_to < line);
    assert!(
        view.ensure_lr_syntax_tree(language, len, 30_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert!(view.lr_syntax_tree(language, len).is_none());
    let indent =
        |state: &EditorState| get_indentation(state, line, IndentOptions::default(), None).unwrap();
    let fold = |state: &EditorState| foldable_in_state(state, open_line, opening + 1);
    assert_eq!(indent(view.state()), None);
    assert_eq!(fold(view.state()), None);
    assert!(insert_bracket(view.state(), key).unwrap().is_some());
    view.set_selection(EditorSelection::single(opening, opening))
        .unwrap();
    let initial = state_bracket_matches(view.state()).unwrap();
    assert!(initial.iter().all(|hit| {
        hit.end
            .as_ref()
            .is_none_or(|end| end.end <= prefix.parsed_to)
    }));
    assert!(view.force_lr_parsing(language, len, 0).unwrap());
    assert_eq!(indent(view.state()), Some(2));
    assert_eq!(fold(view.state()), Some(opening + 1..len - 1));
    let matches = state_bracket_matches(view.state()).unwrap();
    assert_eq!(matches[0].start, opening..opening + 1);
    assert_eq!(matches[0].end, Some(len - 1..len));
    view.set_selection(EditorSelection::single(quote, quote))
        .unwrap();
    assert!(insert_bracket(view.state(), key).unwrap().is_none());
    assert_eq!(view.state().text().as_str(), source);
}
