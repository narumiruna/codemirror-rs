//! Hook entry, raw token exit, and stream document queries against the 6.5.5 capture.
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};

use codemirror_language::StreamSettings;
use codemirror_legacy_modes::legacy_modes::{
    LegacyClikeCallbacks, LegacyClikeConfig, LegacyClikeContext, LegacyClikeHookResult as Result,
    LegacyClikeIndentKind as Kind, LegacyClikeLineType, LegacyClikeState, LegacyClikeTokenizer,
    LegacyClikeWords, clike,
};
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::{StreamParser, StringStream, read_token};
use regex::Regex;
use serde_json::{Value, json};

mod support;

fn observed(s: &LegacyClikeState) -> Value {
    let stack: Vec<_> = s
        .contexts()
        .iter()
        .map(|c| {
            let kind = match c.kind() {
                Kind::Top => "top".into(),
                Kind::Statement => "statement".into(),
                Kind::Delimiter(ch) => ch.to_string(),
            };
            json!([kind, c.info.as_deref(), c.indented, c.column, c.align])
        })
        .collect();
    json!([
        s.prev_token,
        s.start_of_line,
        s.indented,
        match s.type_at_end_of_line {
            LegacyClikeLineType::Missing => json!("missing"),
            LegacyClikeLineType::Undefined => Value::Null,
            LegacyClikeLineType::Bool(value) => json!(value),
        },
        s.tokenizer().is_some(),
        s.user_data,
        stack
    ])
}

#[derive(Default, Debug)]
struct Hooks(Mutex<Vec<Value>>);

impl LegacyClikeCallbacks for Hooks {
    fn character(
        &self,
        ch: u16,
        s: &mut codemirror_stream_parser::utf16::StringStream<'_>,
        st: &mut LegacyClikeState,
    ) -> Result {
        match char::from_u32(ch.into()).unwrap_or('\0') {
            '@' if st.current_context().kind() == Kind::Delimiter(')') => {
                s.eat(&[110]);
            }
            '%' => {
                st.user_data = json!("from-char");
                return Result::Style("meta");
            }
            _ => {}
        }
        Result::Continue
    }
    fn token(
        &self,
        s: &mut codemirror_stream_parser::utf16::StringStream<'_>,
        st: &mut LegacyClikeState,
        style: Option<&str>,
    ) -> Result {
        let word = String::from_utf16(s.current()).unwrap();
        self.0
            .lock()
            .unwrap()
            .push(json!([word, s.column(), style, observed(st)]));
        match word.as_str() {
            "seed" | "key" | "other" => st.user_data = json!(word),
            "x" => {
                s.eat(&[33]);
                return Result::Owned(format!(
                    "{} strong",
                    if st.user_data == "key" {
                        "atom"
                    } else {
                        "number"
                    }
                ));
            }
            "carry"
                if st
                    .prev_token
                    .as_deref()
                    .is_some_and(|s| s.contains(" strong")) =>
            {
                return Result::Owned(st.prev_token.as_ref().unwrap().to_string());
            }
            "mask" => return Result::Unstyled,
            "branch" | "!" => return Result::Style(""),
            "make" => return Result::Style("atom"),
            "open" => {
                let label = st.user_data.take();
                st.set_tokenizer(Some(LegacyClikeTokenizer::new(move |s, state| {
                    s.skip_to_end();
                    if s.current().iter().copied().eq("stop".encode_utf16()) {
                        state.set_tokenizer(None);
                    }
                    Some(Cow::Borrowed(if label == "key" {
                        "string"
                    } else {
                        "number"
                    }))
                })));
            }
            "mutate" => {
                let c = st.current_context_mut();
                c.align = Some(true);
                c.column = 12;
            }
            "bonus" => st.indented = 9,
            "z" if st.prev_token.as_deref() == Some("string") => return Result::Style("def"),
            _ => {}
        }
        Result::Continue
    }
    fn indent(
        &self,
        st: &LegacyClikeState,
        ctx: &LegacyClikeContext,
        after: &[u16],
        unit: usize,
    ) -> Option<i128> {
        match String::from_utf16(after).ok()?.as_str() {
            "bonus" => Some((ctx.column + unit + usize::from(st.user_data == "key")) as i128),
            "case" => Some(-(unit as i128)),
            _ => None,
        }
    }
}

fn config(id: &str, hooks: Arc<Hooks>) -> LegacyClikeConfig {
    let words = |s: &str| LegacyClikeWords::List(s.split(' ').map(str::to_string).collect());
    let re = |s| Some(Regex::new(s).unwrap());
    LegacyClikeConfig {
        name: Some("stateful".into()),
        keywords: words("branch 10 key 2 02 make switch"),
        types: words("Type"),
        builtin: words("fixed"),
        atoms: words("yes"),
        block_keywords: words("branch"),
        def_keywords: words("make"),
        is_reserved_identifier: Some(|w| w == "_r"),
        is_punctuation_char: re(r"[()\[\]{};,%]"),
        number_start: re("#"),
        number: re("^#[0-9]+"),
        is_operator_char: re("[!^]"),
        is_identifier_char: re(r"[\w-]"),
        namespace_separator: Some("::".into()),
        multi_line_strings: true,
        type_first_definitions: true,
        style_defs: id != "options",
        statement_indent_unit: 7,
        dont_align_calls: true,
        indent_statements: id != "off",
        indent_switch: id != "off",
        dont_indent_statements: re("^(branch|mutate)$"),
        allman_indentation: id == "history",
        language_data: Some(|data| data.with("fixture", "callbacks")),
        callbacks: Some(hooks),
        ..Default::default()
    }
}

#[test]
fn copied_line_states_and_warm_documents_match_pinned_callbacks() {
    let settings = StreamSettings {
        tab_size: 8.try_into().unwrap(),
        indent_unit: 3,
    };
    for row in include_str!("fixtures/clike_callbacks.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let hooks = Arc::new(Hooks::default());
        let mode = clike(config(row["id"].as_str().unwrap(), hooks.clone()));
        let lang = mode.language();
        let source = row["source"].as_str().unwrap();
        let remove = row["remove"].as_str().unwrap();
        let insert = row["insert"].as_str().unwrap();
        let at = source.find(remove).unwrap();
        let mut doc = lang.parse(Text::new(source), settings).unwrap();
        let data = doc.language_data_at(0).unwrap();
        assert_eq!(mode.name(), Some("stateful"));
        assert_eq!(data.get::<&str>("fixture"), Some(&"callbacks"));
        assert_eq!(
            json!(data.get::<Vec<String>>("autocomplete")),
            row["autocomplete"]
        );
        let trigger = data.get::<fn(&str) -> bool>("indentOnInput").unwrap();
        assert_eq!(
            json!(["{}", "case x:", "}", "{", "x"].map(trigger)),
            row["trigger"]
        );

        // The unchanged first line is a real stream checkpoint for both edits.
        let mut checkpoint = mode.start_state(3);
        let read_line = |line: &str, state: &mut LegacyClikeState| {
            let mut stream = StringStream::new(line, settings.tab_size, 3);
            let mut tokens = Vec::new();
            hooks.0.lock().unwrap().clear();
            while !stream.eol() {
                let tok = read_token(&mode, state, 0, &mut stream).unwrap();
                let pos = |p| line[..p].encode_utf16().count();
                tokens.push(json!([pos(tok.range.start), pos(tok.range.end), tok.style]));
            }
            json!([tokens, *hooks.0.lock().unwrap(), observed(state)])
        };
        let first = read_line("seed;", &mut checkpoint);
        for (index, (stage, old, new)) in [
            ("before", "", ""),
            ("after", remove, insert),
            ("before", insert, remove),
        ]
        .into_iter()
        .enumerate()
        {
            if index != 0 {
                hooks.0.lock().unwrap().clear();
                doc.apply_changes(
                    &ChangeSet::single(Change::new(at..at + old.len(), new)).unwrap(),
                )
                .unwrap();
                let calls = hooks.0.lock().unwrap();
                assert!(!calls.is_empty());
                if row["id"] == "resume" {
                    // The first token comes from the previously installed custom scanner.
                    assert_eq!(calls[0][2], "string");
                    assert!(matches!(calls[0][0].as_str(), Some("stop" | "middle")));
                }
                if row["id"] == "owned" {
                    assert_eq!(calls[0][3][0], "atom strong");
                }
                assert!(
                    !calls.iter().any(|v| v[0] == "seed"),
                    "edit reparsed an unchanged line"
                );
            }
            let expected = &row[stage];
            assert_eq!(
                support::snapshot(&doc),
                json!({"spans":expected["spans"],"indents":expected["indents"]}),
                "{} {stage}",
                row["id"]
            );
            assert_eq!(first, expected["raw"][0]);
            let mut state = mode.copy_state(&checkpoint);
            for (i, line) in doc.text().as_str().split('\n').enumerate().skip(1) {
                assert_eq!(
                    read_line(line, &mut state),
                    expected["raw"][i],
                    "{} {stage} line {i}: {line}",
                    row["id"]
                );
            }
        }
    }
}
