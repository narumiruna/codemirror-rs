use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, Precedence,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, LanguageData,
        StateContext, StateField, Text, TextInput, TransactionChanges, TransactionSpec,
        close_brackets::{CloseBracketData, close_brackets, insert_bracket},
        commands::{CommentMode, CommentStyle, CommentTokens, comment_with_language_data},
        language_data_provider,
    },
};
use serde_json::{Value, json};

const UNIT_KEY: &[u16] = &[0xd800];

type Calls = Arc<Mutex<Vec<Value>>>;

fn provider(
    id: &'static str,
    calls: &Calls,
    records: impl Fn(&StateContext<'_>, usize, Assoc) -> Vec<Arc<LanguageData>> + Send + Sync + 'static,
) -> Extension {
    let calls = calls.clone();
    language_data_provider(move |state, at, side| {
        let bias = if side == Assoc::Before { -1 } else { 1 };
        calls.lock().unwrap().push(json!([
            id,
            at,
            bias,
            state.text().len(),
            state.selection().main().head()
        ]));
        records(state, at, side)
    })
}

fn primary(id: &'static str, calls: &Calls) -> Extension {
    provider(id, calls, move |state, at, side| {
        if at > 8 || at == 8 && side == Assoc::After {
            return Vec::new();
        }
        let bias = if side == Assoc::Before { -1 } else { 1 };
        let chars: Arc<[u16]> = if at == 2 {
            &[][..]
        } else if id == "initial" {
            &[45, 0xd800]
        } else {
            &[46, 0xd83d]
        }
        .into();
        let mark = id.encode_utf16().chain([0xdfff]).collect::<Vec<_>>();
        vec![
            Arc::new(
                LanguageData::default()
                    .with("name", format!("{id}:{}:{bias}", state.text().len()))
                    .with("wordChars", chars)
                    .with_units(UNIT_KEY, mark),
            ),
            Arc::new(
                LanguageData::default()
                    .with("name", format!("{id}:second"))
                    .with("wordChars", vec![42u16]),
            ),
        ]
    })
    .with_precedence(Precedence::High)
}

fn report(state: &EditorState, expected: &Value, calls: &Calls) {
    let phase = expected["phase"].as_str().unwrap();
    let clusters: &[&[u16]] = &[
        &[45],
        &[46],
        &[35],
        &[0xd800],
        &[0xd83d],
        &[0xde00],
        &[0xd83d, 0xde00],
        &[88],
        &[32],
        &[9, 0xa0],
    ];
    for query in expected["queries"].as_array().unwrap() {
        let at = query["at"].as_u64().unwrap() as usize;
        let sides = [Assoc::Before, Assoc::After].map(|side| {
            let name = state.language_data_at::<String>("name", at, side).unwrap();
            let mark = state
                .language_data_at_units::<Vec<u16>>(UNIT_KEY, at, side)
                .unwrap();
            json!([name, mark])
        });
        let categorizer = state.char_categorizer(at);
        let word = state.word_range_at(at).map(|word| [word.start, word.end]);
        let categories: Vec<_> = clusters
            .iter()
            .map(|cluster| format!("{:?}", categorizer.category(cluster)))
            .collect();
        assert_eq!(
            json!({"at":at,"sides":sides,"categories":categories,"word":word}),
            *query,
            "{phase}: {at}"
        );
    }
    let actual = std::mem::take(&mut *calls.lock().unwrap());
    assert_eq!(json!(actual), expected["calls"], "{phase}: query order");
}

#[test]
fn contextual_language_records_match_pinned_start_and_result_states() {
    let rows: Vec<Value> = include_str!("fixtures/utf16_language_data.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let calls: Calls = Arc::default();
    let slot = Compartment::new();
    let fallback = provider("fallback", &calls, |_, at, _| {
        vec![
            Arc::new(
                LanguageData::default()
                    .with("name", format!("fallback:{at}"))
                    .with("wordChars", vec![35u16]),
            ),
            Arc::new(
                LanguageData::default()
                    .with("name", "tail".to_string())
                    .with_units(UNIT_KEY, vec![0xd83du16]),
            ),
        ]
    });
    let appended = provider("appended", &calls, |_, _, _| {
        vec![Arc::new(
            LanguageData::default()
                .with("name", "appended".to_string())
                .with_units(UNIT_KEY, vec![0xdcccu16])
                .with("wordChars", vec![63u16]),
        )]
    })
    .with_precedence(Precedence::Low);
    let observer = StateField::new(
        |_| Ok(None::<[Vec<String>; 2]>),
        |_, tr| {
            Ok(Some([
                tr.start().language_data_at("name", 2, Assoc::Before)?,
                tr.state().language_data_at("name", 2, Assoc::Before)?,
            ]))
        },
    );
    let original = Text::from_json(r#"["a😀-b#c",".\ud800x"]"#).unwrap();
    let before = EditorState::new_with_extensions(
        TextInput::Text(&original),
        EditorSelection::single(2, 2),
        Extension::group([
            fallback,
            (&observer).into(),
            slot.of(primary("initial", &calls)),
        ]),
    )
    .unwrap();
    report(&before, &rows[0], &calls);
    let change = ChangeSet::of(
        original.len(),
        [Change::new(10..10, Text::from_lines(&[&[122]]).unwrap())],
    )
    .unwrap();
    let after = before
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&change)),
            selection: Some(&EditorSelection::single(3, 3)),
            effects: &[
                slot.reconfigure(primary("changed", &calls)),
                appended.append(),
            ],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&before)
        .unwrap()
        .state;
    assert_eq!(
        json!(*after.field(&observer).unwrap().unwrap()),
        rows[1]["observed"]
    );
    assert_eq!(
        json!(std::mem::take(&mut *calls.lock().unwrap())),
        rows[1]["updateCalls"]
    );
    report(&after, &rows[1], &calls);
    report(&before, &rows[2], &calls);
    let removed = after
        .resolve_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(Extension::default())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&after)
        .unwrap()
        .state;
    assert_eq!(
        json!(*removed.field(&observer).unwrap().unwrap()),
        rows[3]["observed"]
    );
    assert_eq!(
        json!(std::mem::take(&mut *calls.lock().unwrap())),
        rows[3]["updateCalls"]
    );
    report(&removed, &rows[3], &calls);
    assert!(
        removed
            .language_data_objects(usize::MAX, Assoc::After)
            .unwrap()
            .is_empty()
    );
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn commands_share_typed_data_and_use_the_requested_side() {
    let comment = Arc::new(CommentTokens {
        line: Some(vec![35]),
        block: None,
    });
    let brackets = CloseBracketData {
        brackets: Some(vec![vec![91]]),
        ..CloseBracketData::default()
    };
    let tagged = Arc::new(
        LanguageData::default()
            .with_shared("commentTokens", comment.clone())
            .with("closeBrackets", brackets)
            .with("tag", 0usize)
            .with_units(&[116, 97, 103], 1usize)
            .with("wordChars", Vec::<u16>::new()),
    );
    assert_eq!(tagged.get::<usize>("tag"), Some(&1));
    assert!(Arc::ptr_eq(
        &comment,
        &tagged.get_shared("commentTokens").unwrap()
    ));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let data = language_data_provider({
        let seen = seen.clone();
        move |_, at, side| {
            seen.lock().unwrap().push((at, side));
            vec![tagged.clone()]
        }
    });
    let fallback = codemirror_rs::utf16::StateConfig::default()
        .with_word_characters(|_, _| panic!("empty typed wordChars must mask the fallback"));
    let units: Vec<_> = "a".encode_utf16().collect();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(1, 1),
        Extension::group([data, fallback.into(), close_brackets()]),
    )
    .unwrap();
    let tx = comment_with_language_data(&state, CommentMode::Comment, CommentStyle::Line)
        .unwrap()
        .unwrap()
        .apply(&state)
        .unwrap();
    assert_eq!(tx.state.text().to_units(), [35, 32, 97]);
    let tx = insert_bracket(&state, &[91])
        .unwrap()
        .unwrap()
        .apply(&state)
        .unwrap();
    assert_eq!(tx.state.text().to_units(), [97, 91, 93]);
    assert_eq!(state.word_range_at(1), Some(0..1));
    assert_eq!(
        *seen.lock().unwrap(),
        [(0, Assoc::After), (1, Assoc::Before), (1, Assoc::Before)]
    );
}
