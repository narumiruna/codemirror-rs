//! Replay headless snippet transactions from the pinned CodeMirror packages.

use codemirror_autocomplete::{
    Snippet,
    snippet::utf16::{
        active_snippet, clear_snippet, insert_snippet, next_snippet_field, previous_snippet_field,
    },
};
use codemirror_state::{
    EditError,
    utf16::{
        ChangePermission, ChangeSpec, EditorSelection, EditorState, SelectionRange, StateConfig,
        Text, TextInput, TransactionChanges, TransactionPlan, TransactionSpec,
    },
};

#[test]
fn replay_pinned_snippet_lifecycle() {
    let mut context = None;
    for row in include_str!("fixtures/snippet_utf16_lifecycle.tsv").lines() {
        let columns: Vec<_> = row.split('\t').collect();
        if let ["case", name, mode, sep, indent, doc, selection] = columns[..] {
            let mut config = StateConfig::new(&units(sep), mode != "single");
            if mode == "reject" {
                config = config.with_change_filter(|_, _| ChangePermission::Reject);
            } else if mode == "readonly" {
                config = config.with_read_only(true);
            }
            let state = EditorState::new_with_config(
                TextInput::Text(&text(doc)),
                decode_selection(selection),
                config,
            )
            .unwrap();
            context = Some((name, units(indent), state));
            continue;
        }
        let [
            action,
            arg,
            scroll,
            effects,
            explicit,
            doc,
            selection,
            next,
            prev,
        ] = columns[..]
        else {
            panic!("invalid fixture row: {row}");
        };
        let (name, indent, state) = context.as_mut().unwrap();
        let label = format!("{name}: {action} {arg}");
        let plan =
            step(state, indent, action, arg).unwrap_or_else(|err| panic!("{label}: {err:?}"));
        if let Some(plan) = plan {
            assert_eq!(
                u8::from(plan.scroll_into_view).to_string(),
                scroll,
                "{label}"
            );
            assert_eq!(plan.effects.len().to_string(), effects, "{label}");
            assert_eq!(
                encode_selection(plan.selection.as_ref()),
                explicit,
                "{label}"
            );
            *state = plan.apply(state).unwrap().state;
        } else {
            assert_eq!(scroll, "-", "{label}: command should have dispatched");
        }
        assert_eq!(state.text(), &text(doc), "{label}");
        assert_eq!(
            encode_selection(Some(state.selection())),
            selection,
            "{label}"
        );
        let session = active_snippet(state).unwrap();
        assert_eq!(session.is_some(), next == "1", "{label}: has next");
        assert_eq!(
            session.is_some_and(|session| session.active_field() > 0),
            prev == "1",
            "{label}: has previous"
        );
    }
}

#[test]
fn occurrence_snapshot_uses_tab_indices_in_template_order() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let template = Snippet::parse("${2:😀}/${1:x}/${1:è}${0}");
    let inserted = insert_snippet(&state, &template, 0..0, &[])
        .unwrap()
        .apply(&state)
        .unwrap();
    let live = active_snippet(&inserted.state).unwrap().unwrap();
    assert_eq!(live.active_field(), 0);
    assert_eq!(
        live.occurrences().collect::<Vec<_>>(),
        [(1, 0..2), (0, 3..4), (0, 5..6), (2, 6..6)]
    );
    assert!(active_snippet(&state).unwrap().is_none());
}

#[test]
fn invalid_replacement_is_rejected_before_starting_tracking() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let template = Snippet::parse("${1:ok}${0}");
    assert!(matches!(
        insert_snippet(&state, &template, 0..1, &[]),
        Err(EditError::InvalidRange)
    ));
    assert!(active_snippet(&state).unwrap().is_none());
}

fn step(
    state: &EditorState,
    indent: &[u16],
    action: &str,
    arg: &str,
) -> Result<Option<TransactionPlan>, EditError> {
    let plan = match action {
        "insert" | "change" => {
            let mut parts = arg.splitn(3, ':');
            let from = parts.next().unwrap().parse().unwrap();
            let to = parts.next().unwrap().parse().unwrap();
            let content = units(parts.next().unwrap());
            if action == "insert" {
                let template = Snippet::parse(&String::from_utf16(&content).unwrap());
                insert_snippet(state, &template, from..to, indent)?
            } else {
                let payload = Text::from_lines(&[&content])?;
                state.resolve_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: from..to,
                        insert: TextInput::Text(&payload),
                    }])),
                    ..TransactionSpec::default()
                }])?
            }
        }
        "replace" => {
            let payload = Text::from_lines(&[&units(arg)])?;
            let edit = state
                .replace_selection(TextInput::Text(&payload))?
                .into_plan();
            state.resolve_transaction(&[edit.as_spec()])?
        }
        "select" => {
            let range = decode_range(arg);
            state.resolve_transaction(&[TransactionSpec {
                selection: Some(&EditorSelection::single(range.anchor(), range.head())),
                ..TransactionSpec::default()
            }])?
        }
        "next" => return next_snippet_field(state),
        "prev" => return previous_snippet_field(state),
        "clear" => return clear_snippet(state),
        other => panic!("invalid action: {other}"),
    };
    Ok(Some(plan))
}

fn units(value: &str) -> Vec<u16> {
    if value.is_empty() {
        return Vec::new();
    }
    value
        .split(',')
        .map(|unit| u16::from_str_radix(unit, 16).unwrap())
        .collect()
}

fn text(value: &str) -> Text {
    let lines: Vec<_> = value.split('|').map(units).collect();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn decode_range(value: &str) -> SelectionRange {
    let (anchor, head) = value.split_once(',').unwrap();
    SelectionRange::new(anchor.parse().unwrap(), head.parse().unwrap())
}

fn decode_selection(value: &str) -> EditorSelection {
    let (main, ranges) = value.split_once(':').unwrap();
    EditorSelection::new(
        ranges.split(';').map(decode_range).collect(),
        main.parse().unwrap(),
    )
    .unwrap()
}

fn encode_selection(selection: Option<&EditorSelection>) -> String {
    let Some(selection) = selection else {
        return "-".to_owned();
    };
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| format!("{},{}", range.anchor(), range.head()))
        .collect();
    format!("{}:{}", selection.main_index(), ranges.join(";"))
}
